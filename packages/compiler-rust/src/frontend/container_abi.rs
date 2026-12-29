//! Record arrays reserve field absence before owned layouts exist.
use super::*;
use source_frontend::{flags::ContextFlags, prelude::SymbolId};

struct Owner {
    element: TypeId,
    records: Vec<Node>,
    types: HashSet<TypeId>,
}

fn collect(node: Node, declarations: &mut Vec<Node>, calls: &mut Vec<Node>) {
    if node.kind() == SyntaxKind::VariableDeclaration {
        declarations.push(node);
    }
    if node.kind() == SyntaxKind::CallExpression {
        calls.push(node);
    }
    node.for_each_child(&mut |child| {
        collect(child, declarations, calls);
        false
    });
}

impl Lowerer<'_> {
    pub(super) fn plan_value_layouts(&mut self, files: &[Node]) {
        // `call_target` reads alias tables that later inventories still
        // fill; its cache is only valid inside this fixpoint.
        self.call_target_cache.clear();
        self.call_target_caching = true;
        self.plan_value_layouts_fixpoint(files);
        self.call_target_caching = false;
        self.call_target_cache.clear();
    }

    fn plan_value_layouts_fixpoint(&mut self, files: &[Node]) {
        let trace = std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|value| value == "1");
        let started = std::time::Instant::now();
        self.plan_record_field_writes(files);
        if trace {
            eprintln!(
                "js-rust: value layouts: record field writes ({} ms)",
                started.elapsed().as_millis()
            );
        }
        let owners = self.container_owners(files);
        // A function taking an array element can cache its record layout on
        // the first parameter pass. Reserve missing typed-array elements
        // before that happens. The normal fixpoint still joins all owners.
        for owner in &owners {
            if owner.records.iter().any(|record| {
                record.properties().into_iter().any(|property| {
                    if property.kind() != SyntaxKind::PropertyAssignment
                        || property.initializer().kind() != SyntaxKind::NonNullExpression
                    {
                        return false;
                    }
                    let read = primitives::primitive_source(property.initializer());
                    if read.kind() != SyntaxKind::ElementAccessExpression {
                        return false;
                    }
                    let source = self.checker.get_type_at_location(read.expression());
                    self.standard_byte_type(source).is_some()
                })
            }) {
                self.solve_container_abi(std::slice::from_ref(owner));
            }
        }
        if trace {
            eprintln!(
                "js-rust: value layouts: {} container owners ({} ms)",
                owners.len(),
                started.elapsed().as_millis()
            );
        }
        let mut iteration = 0;
        loop {
            iteration += 1;
            let before = (
                self.js_absence_parameters.len(),
                self.js_null_parameters.len(),
                self.js_absent_fields.len(),
                self.absence_returns.len(),
                self.absence_assignments.len(),
            );
            let pass = std::time::Instant::now();
            self.plan_parameter_abi(files);
            let parameters = pass.elapsed().as_millis();
            self.solve_container_abi(&owners);
            if trace {
                eprintln!(
                    "js-rust: value layouts: iteration {iteration}: parameters {parameters} ms, containers {} ms, sets {:?}",
                    pass.elapsed().as_millis() - parameters,
                    before
                );
            }
            if before
                == (
                    self.js_absence_parameters.len(),
                    self.js_null_parameters.len(),
                    self.js_absent_fields.len(),
                    self.absence_returns.len(),
                    self.absence_assignments.len(),
                )
            {
                break;
            }
        }
    }

    fn container_owners(&mut self, files: &[Node]) -> Vec<Owner> {
        let mut declarations = Vec::new();
        let mut calls = Vec::new();
        for file in files {
            collect(*file, &mut declarations, &mut calls);
        }
        let mut owners = HashMap::new();
        for declaration in declarations {
            let javascript = parameter_abi::is_javascript(declaration);
            // The parser attaches JSDoc @type to the declaration itself.
            // Its array schema needs the same planning as an explicit TS type.
            let annotated = !declaration.type_().is_nil();
            if declaration.name().kind() != SyntaxKind::Identifier
                || (!javascript && !annotated)
                || self.declared(declaration).is_some()
                || declaration.initializer().is_nil()
            {
                continue;
            }
            let initial = receivers::reference_node(declaration.initializer());
            if initial.kind() != SyntaxKind::ArrayLiteralExpression
                || (!annotated
                    && self
                        .checker
                        .get_contextual_type(initial, ContextFlags::NONE)
                        .0
                        != 0)
            {
                continue;
            }
            let array = self.checker.get_type_at_location(declaration.name());
            if !self.checker.is_array_type(array) {
                continue;
            }
            let mut element = self.checker.get_element_type_of_array_type(array);
            // In unchecked JS the checker can erase a local array to any[].
            // Its literal seed still owns a concrete record shape. Never
            // attach a field demand to the shared any type.
            let erased = !annotated && self.checker.ty(element).flags.intersects(TypeFlags::ANY);
            if erased {
                let Some(seed) = initial.elements().into_iter().next() else {
                    continue;
                };
                element = self.checker.get_type_at_location(seed);
            }
            if !self.checker.ty(element).flags.intersects(TypeFlags::OBJECT)
                || !self.checker.get_index_infos_of_type(element).is_empty()
            {
                continue;
            }
            let mut owner = Owner {
                element,
                records: Vec::new(),
                types: HashSet::from([element]),
            };
            for seed in initial.elements() {
                self.container_record(seed, &mut owner, &mut HashSet::new());
            }
            if !owner.records.is_empty() || annotated {
                let symbol = self.symbol(declaration.name());
                if erased
                    && symbol != 0
                    && declaration.parent().flags().intersects(NodeFlags::CONST)
                {
                    // Rechecking a JS object literal can allocate a fresh
                    // TypeId. Retain the one used by the field planner.
                    self.js_array_record_seeds.insert(symbol, element);
                }
                owners.insert(symbol, owner);
            }
        }
        if owners.is_empty() {
            return Vec::new();
        }
        for call in calls {
            let member = call.expression();
            if member.kind() != SyntaxKind::PropertyAccessExpression
                || member.name().text() != "push"
            {
                continue;
            }
            let symbol = self.container_owner(member.expression(), &mut HashSet::new());
            if let Some(owner) = owners.get_mut(&symbol) {
                for argument in call.arguments() {
                    self.container_record(argument, owner, &mut HashSet::new());
                }
            }
        }
        owners.into_values().collect()
    }

    fn solve_container_abi(&mut self, owners: &[Owner]) {
        // Shared record sources connect owners. Join all demands without
        // changing an already published native layout or copying an owner.
        loop {
            let before = self.js_absent_fields.len();
            for owner in owners {
                let fields = self.checker.get_properties_of_type(owner.element).to_vec();
                for field in fields {
                    let name = self.checker.sym(field).name.to_string();
                    let source = self.checker.get_type_of_symbol(field);
                    if self.primitive_type(self.checker.ty(source).flags).is_none() {
                        continue;
                    }
                    let mut absent = owner
                        .types
                        .iter()
                        .any(|id| self.js_absent_fields.contains(&(*id, name.clone())));
                    for record in &owner.records {
                        let mut present = false;
                        for property in record.properties() {
                            if self.data_property_name(property.name()).as_deref() != Some(&name) {
                                continue;
                            }
                            present = true;
                            let value =
                                if property.kind() == SyntaxKind::ShorthandPropertyAssignment {
                                    property.name()
                                } else {
                                    property.initializer()
                                };
                            absent |= self.argument_may_be_absent(value, &mut HashSet::new());
                        }
                        absent |= !present;
                    }
                    if absent {
                        for id in &owner.types {
                            self.js_absent_fields.insert((*id, name.clone()));
                        }
                    }
                }
            }
            if before == self.js_absent_fields.len() {
                break;
            }
        }
    }

    fn container_owner(&mut self, node: Node, seen: &mut HashSet<u32>) -> u32 {
        let node = receivers::reference_node(node);
        if node.kind() != SyntaxKind::Identifier {
            return 0;
        }
        let symbol = self.symbol(node);
        if symbol == 0 || !seen.insert(symbol) {
            return 0;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && !declaration.initializer().is_nil()
            && declaration.type_().is_nil()
            && self.declared(declaration).is_none()
        {
            let initial = receivers::reference_node(declaration.initializer());
            let flags = declaration.parent().flags();
            if initial.kind() == SyntaxKind::Identifier
                && (flags.intersects(NodeFlags::CONST)
                    || (flags.intersects(NodeFlags::LET)
                        && self
                            .symbol_writes(get_source_file_of_node(declaration), symbol)
                            .is_empty()))
            {
                return self.container_owner(initial, seen);
            }
        }
        symbol
    }

    fn container_record(&mut self, node: Node, owner: &mut Owner, seen: &mut HashSet<u32>) {
        let node = receivers::reference_node(node);
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if symbol == 0 || !seen.insert(symbol) {
                return;
            }
            let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
            if declaration.is_nil()
                || declaration.kind() != SyntaxKind::VariableDeclaration
                || declaration.initializer().is_nil()
                || !declaration.type_().is_nil()
                || self.declared(declaration).is_some()
                || !parameter_abi::is_javascript(declaration)
                || self
                    .checker
                    .get_contextual_type(declaration.initializer(), ContextFlags::NONE)
                    .0
                    != 0
            {
                return;
            }
            let count = owner.records.len();
            self.container_record(declaration.initializer(), owner, seen);
            if count != owner.records.len() {
                owner
                    .types
                    .insert(self.checker.get_type_of_symbol(SymbolId(symbol)));
            }
            return;
        }
        if node.kind() != SyntaxKind::ObjectLiteralExpression {
            return;
        }
        if node.properties().into_iter().any(|p| {
            !matches!(
                p.kind(),
                SyntaxKind::PropertyAssignment | SyntaxKind::ShorthandPropertyAssignment
            ) || self.data_property_name(p.name()).is_none()
        }) {
            return;
        }
        owner.types.insert(self.checker.get_type_at_location(node));
        owner.records.push(node);
    }

    pub(super) fn planned_field_read(&mut self, node: Node) -> bool {
        if self.js_absent_fields.is_empty() {
            return false;
        }
        let name = match node.kind() {
            SyntaxKind::PropertyAccessExpression => node.name().text().to_string(),
            SyntaxKind::ElementAccessExpression => {
                let Some(name) = self.literal_property_key(node.argument_expression()) else {
                    return false;
                };
                name
            }
            _ => return false,
        };
        let receiver = receivers::reference_node(node.expression());
        let ty = self.checker.get_type_at_location(receiver);
        if self.js_absent_fields.contains(&(ty, name.clone())) {
            return true;
        }
        if receiver.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(receiver);
            if symbol == 0 {
                return false;
            }
            let ty = self.checker.get_type_of_symbol(SymbolId(symbol));
            if self.js_absent_fields.contains(&(ty, name.clone())) {
                return true;
            }
        }
        // A read from an erased array (also through a const binding) has
        // no record type of its own. Consult the originating seed instead.
        if self.js_array_record_seeds.is_empty() || !parameter_abi::is_javascript(node) {
            return false;
        }
        let indexed = if receiver.kind() == SyntaxKind::Identifier {
            let symbol = self.container_owner(receiver, &mut HashSet::new());
            let Some(value) = self.const_initializer(symbol) else {
                return false;
            };
            value
        } else {
            receiver
        };
        if indexed.kind() != SyntaxKind::ElementAccessExpression {
            return false;
        }
        let owner = self.container_owner(indexed.expression(), &mut HashSet::new());
        self.js_array_record_seeds
            .get(&owner)
            .is_some_and(|seed| self.js_absent_fields.contains(&(*seed, name)))
    }
}
