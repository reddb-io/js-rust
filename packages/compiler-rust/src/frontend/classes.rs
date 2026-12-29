//! Class identities, definition-time effects and demand-driven constructor bodies.
use super::*;
use source_frontend::prelude::{SignatureKind, SymbolId, get_source_file_of_node};
use std::collections::VecDeque;

pub(super) fn parameter_property(node: Node) -> bool {
    node.modifier_flags().intersects(
        ModifierFlags::PUBLIC
            | ModifierFlags::PRIVATE
            | ModifierFlags::PROTECTED
            | ModifierFlags::READONLY,
    )
}

fn direct_static_super(node: Node) -> bool {
    node.kind() == SyntaxKind::PropertyAccessExpression
        && node.expression().kind() == SyntaxKind::SuperKeyword
}

fn static_super_initializer(node: Node) -> bool {
    if direct_static_super(node) {
        return true;
    }
    if node.kind() != SyntaxKind::BinaryExpression
        || !matches!(
            node.operator_token().kind(),
            SyntaxKind::PlusToken
                | SyntaxKind::MinusToken
                | SyntaxKind::AsteriskToken
                | SyntaxKind::SlashToken
                | SyntaxKind::PercentToken
                | SyntaxKind::AsteriskAsteriskToken
                | SyntaxKind::AmpersandToken
                | SyntaxKind::BarToken
                | SyntaxKind::CaretToken
                | SyntaxKind::LessThanLessThanToken
                | SyntaxKind::GreaterThanGreaterThanToken
                | SyntaxKind::GreaterThanGreaterThanGreaterThanToken
                | SyntaxKind::LessThanToken
                | SyntaxKind::LessThanEqualsToken
                | SyntaxKind::GreaterThanToken
                | SyntaxKind::GreaterThanEqualsToken
                | SyntaxKind::EqualsEqualsEqualsToken
                | SyntaxKind::ExclamationEqualsEqualsToken
                | SyntaxKind::EqualsEqualsToken
                | SyntaxKind::ExclamationEqualsToken
                | SyntaxKind::AmpersandAmpersandToken
                | SyntaxKind::BarBarToken
                | SyntaxKind::QuestionQuestionToken
        )
    {
        return false;
    }
    [node.left(), node.right()]
        .iter()
        .all(|operand| direct_static_super(*operand) || !static_methods::reads_super(*operand))
}

type LexicalCapture = (u32, Node, Type);

#[derive(Clone)]
struct Definition {
    node: Node,
    name: String,
    file: String,
    base: Option<usize>,
    resolved: bool,
    resolving: bool,
    signature: Option<Vec<Param>>,
    token: Option<Local>,
    captures: Vec<LexicalCapture>,
}

/// Classes in declaration order. A name never changes once it is registered.
#[derive(Clone, Default)]
struct Definitions {
    list: Vec<Snapshot<Definition>>,
    names: HashMap<String, usize>,
}

impl Definitions {
    fn push(&mut self, definition: Definition) {
        self.names
            .entry(definition.name.clone())
            .or_insert(self.list.len());
        self.list.push(definition.into());
    }

    fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }
}

impl std::ops::Deref for Definitions {
    type Target = [Snapshot<Definition>];

    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl std::ops::DerefMut for Definitions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.list
    }
}

/// The layout of each class once its members are known.
#[derive(Clone, Default)]
pub(super) struct Layouts(Vec<Option<Snapshot<ir::Class>>>);

impl Layouts {
    fn push(&mut self, layout: Option<ir::Class>) {
        self.0.push(layout.map(Snapshot::from));
    }

    pub(super) fn into_classes(self) -> impl Iterator<Item = ir::Class> {
        self.0.into_iter().flatten().map(Snapshot::into_inner)
    }
}

impl std::ops::Deref for Layouts {
    type Target = [Option<Snapshot<ir::Class>>];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Layouts {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Clone, Default)]
pub(super) struct ClassGraph {
    definitions: Snapshot<Definitions>,
    symbols: Snapshot<HashMap<u32, usize>>,
    pub layouts: Snapshot<Layouts>,
    pending: Snapshot<VecDeque<usize>>,
    layout_active: Snapshot<HashSet<usize>>,
    layout_deferred: Snapshot<VecDeque<usize>>,
    methods: Snapshot<HashMap<(usize, String), Signature>>,
    borrowed_methods: Snapshot<HashMap<(usize, String, String), Signature>>,
    static_methods: Snapshot<HashMap<(usize, usize, String), Signature>>,
    static_extracted_methods: Snapshot<HashMap<(usize, usize, String), Signature>>,
    static_accessors: Snapshot<HashMap<(usize, usize, String), Signature>>,
    /// Whether an assignment replaces the static method of a class.
    replaced_statics: Snapshot<HashMap<(usize, String), bool>>,
    /// Bodies of static members read through an untyped class value, with
    /// the declaring class.
    static_values: Snapshot<HashMap<String, usize>>,
    /// The name of the class whose static value body is being lowered. It
    /// reads the class that the function value was created for.
    own_class_symbol: Option<u32>,
    symbol_nodes: Snapshot<HashMap<(usize, ir::SymbolMethodKey), Node>>,
    symbol_signatures: Snapshot<HashMap<(usize, ir::SymbolMethodKey), Signature>>,
    accessors: Snapshot<HashMap<(usize, String, bool), Signature>>,
    private_slots: Snapshot<HashMap<u32, private_slots::Slot>>,
    private_method_signatures: Snapshot<HashMap<String, Signature>>,
    prototype_fields: Snapshot<HashMap<(usize, String), Node>>,
    /// The classes that each `prototype_fields` name is assigned on.
    prototype_names: Snapshot<HashMap<String, Vec<usize>>>,
    method_queue: Snapshot<VecDeque<Signature>>,
    deferred_erased_methods: Snapshot<Vec<(Node, String)>>,
    dynamic_extracted_names: Snapshot<HashSet<String>>,
    pub(super) dynamic_writes: Snapshot<std::collections::BTreeSet<String>>,
    deferred_interface_methods: Snapshot<Vec<(TypeId, Vec<String>)>>,
    boxed_slots: Snapshot<Vec<(String, ir::Global)>>,
}

impl ClassGraph {
    pub(in crate::frontend) fn note_dynamic_method_extraction(&mut self, name: &str) {
        self.dynamic_extracted_names.insert(name.to_owned());
    }

    pub(in crate::frontend) fn missing_dynamic_method_specializations(
        &self,
    ) -> Vec<(usize, String, Node)> {
        let mut pending = self
            .methods
            .iter()
            .filter(|((owner, name), _)| {
                self.dynamic_extracted_names.contains(name)
                    && !self.borrowed_methods.contains_key(&(
                        *owner,
                        name.clone(),
                        "\0dynamic".into(),
                    ))
            })
            .filter_map(|((owner, name), _)| {
                self.method(*owner, name)
                    .map(|(owner, node)| (owner, name.clone(), node))
            })
            // `abstract toString(): string` (Recker's scrape Node) has no
            // implementation of its own: erased dispatch reaches the concrete
            // overrides, which are requested as their own candidates.
            .filter(|(_, _, node)| !node.modifier_flags().intersects(ModifierFlags::ABSTRACT))
            .collect::<Vec<_>>();
        pending.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        pending
    }
    pub(in crate::frontend) fn register_symbol(&mut self, symbol: u32, class: usize) {
        self.symbols.insert(symbol, class);
    }

    pub(super) fn contains_source_class(&self, symbol: u32) -> bool {
        self.symbols.get(&symbol).is_some_and(|&index| {
            let node = self.definitions[index].node;
            !node.is_nil()
                && matches!(
                    node.kind(),
                    SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                )
                && !node.flags().intersects(NodeFlags::AMBIENT)
        })
    }

    /// The nearest declaration of getter `name` for class `class_name`
    /// (walking its base classes), with the owning class index.
    pub(in crate::frontend) fn getter_candidate(
        &self,
        class_name: &str,
        name: &str,
    ) -> Option<(usize, Node)> {
        let mut index = self.definitions.iter().position(|d| d.name == class_name)?;
        loop {
            let class = self.definitions[index].node;
            if !class.is_nil()
                && let Some(getter) = class.members().into_iter().find(|member| {
                    member.kind() == SyntaxKind::GetAccessor
                        && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                        && member.name().text() == name
                })
            {
                return Some((index, getter));
            }
            index = self.definitions[index].base?;
        }
    }

    /// Whether the class bound to `symbol` declares a get/set accessor `name`.
    pub(in crate::frontend) fn declares_accessor(&self, symbol: u32, name: &str) -> bool {
        self.symbols.get(&symbol).copied().is_some_and(|index| {
            let class = self.definitions[index].node;
            !class.is_nil()
                && class.members().into_iter().any(|member| {
                    matches!(
                        member.kind(),
                        SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
                    ) && member.name().text() == name
                })
        })
    }

    pub(in crate::frontend) fn has_identity(&self, symbol: u32) -> bool {
        self.symbols.contains_key(&symbol)
    }

    pub(in crate::frontend) fn nominal_identity_type(
        &mut self,
        symbol: u32,
        constructor: bool,
    ) -> Option<Type> {
        let index = *self.symbols.get(&symbol)?;
        if self.layouts[index].is_none()
            && !self.layout_active.contains(&index)
            && !self.layout_deferred.contains(&index)
        {
            self.layout_deferred.push_back(index);
        }
        let class_name = self.definitions[index].name.clone();
        Some(if constructor {
            Type::Classval { class_name }
        } else {
            Type::Object { class_name }
        })
    }

    pub(in crate::frontend) fn defer_interface_methods(
        &mut self,
        interface: TypeId,
        names: Vec<String>,
    ) {
        if !self
            .deferred_interface_methods
            .iter()
            .any(|(existing, _)| *existing == interface)
        {
            self.deferred_interface_methods.push((interface, names));
        }
    }

    pub(in crate::frontend) fn take_deferred_interface_methods(
        &mut self,
    ) -> Vec<(TypeId, Vec<String>)> {
        std::mem::take(&mut self.deferred_interface_methods)
    }

    pub(in crate::frontend) fn source_class_candidates(&self) -> Vec<(usize, Node)> {
        self.definitions
            .iter()
            .enumerate()
            .filter(|(_, definition)| !definition.node.is_nil())
            .map(|(index, definition)| (index, definition.node))
            .collect()
    }

    pub(in crate::frontend) fn method_candidate(
        &self,
        class: usize,
        name: &str,
    ) -> Option<(usize, Node)> {
        self.method(class, name)
    }

    pub(in crate::frontend) fn dynamic_method_candidates_for_type(
        &self,
        source: &Type,
        name: &str,
        unions: &[ir::Union],
    ) -> Vec<Node> {
        let arms = match source {
            Type::Union { union_id } => unions[*union_id].arms.clone(),
            other => vec![other.clone()],
        };
        let mut demanded = Vec::new();
        for arm in arms {
            let Type::Object { class_name } = arm else {
                continue;
            };
            // We already have the child index. Looking up its name again for
            // each candidate makes a single dispatch scan quadratic in classes.
            for index in 0..self.definitions.len() {
                if self.subclass_at(index, &class_name)
                    && let Some((_, method)) = self.method_candidate(index, name)
                    // `protected abstract getEnvApiKey()` (Recker's AI
                    // providers) has no implementation; the subclasses'
                    // overrides are the candidates erased dispatch reaches.
                    && !method.modifier_flags().intersects(ModifierFlags::ABSTRACT)
                    && !demanded.contains(&method)
                {
                    demanded.push(method);
                }
            }
        }
        demanded
    }

    /// Members that untyped accesses can reach: by a name in `invoked` on a
    /// class in `boxed`, and by any name on a class in `computed`, whose key
    /// is only known at runtime. Each has its owning class and name.
    pub(in crate::frontend) fn base_name(&self, class_name: &str) -> Option<String> {
        let index = self.definition_index_for_name(class_name)?;
        let base = self.definitions[index].base?;
        Some(self.definitions[base].name.clone())
    }

    pub(in crate::frontend) fn erased_member_demand(
        &self,
        kind: ErasedMember,
        boxed: &std::collections::BTreeSet<String>,
        invoked: &std::collections::BTreeSet<String>,
        computed: &std::collections::BTreeSet<String>,
    ) -> Vec<(usize, Node, String)> {
        let mut demanded = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for index in 0..self.definitions.len() {
            let mut chain = vec![index];
            while let Some(base) = self.definitions[chain[chain.len() - 1]].base {
                if chain.contains(&base) {
                    break;
                }
                chain.push(base);
            }
            let reaches = |classes: &std::collections::BTreeSet<String>| {
                chain
                    .iter()
                    .any(|index| classes.contains(&self.definitions[*index].name))
            };
            let any_name = reaches(computed);
            if !any_name && !reaches(boxed) {
                continue;
            }
            // The first declaration on the chain is the one a read finds.
            let mut names = std::collections::HashSet::new();
            for owner in chain {
                let node = self.definitions[owner].node;
                if node.is_nil() {
                    continue;
                }
                for member in node.members().into_iter().rev() {
                    if !kind.declares(member) {
                        continue;
                    }
                    let name = member.name().text();
                    if (any_name || invoked.contains(name))
                        && names.insert(name.to_string())
                        && !member.modifier_flags().intersects(ModifierFlags::ABSTRACT)
                        && seen.insert(declarations::Key::of(member))
                    {
                        demanded.push((owner, member, name.to_string()));
                    }
                }
            }
        }
        demanded
    }

    pub(in crate::frontend) fn defer_dynamic_method_for_type(
        &mut self,
        source: &Type,
        name: &str,
        unions: &[ir::Union],
    ) {
        for method in self.dynamic_method_candidates_for_type(source, name, unions) {
            self.defer_erased_method(method, name.to_owned());
        }
    }

    pub(in crate::frontend) fn defer_erased_method(&mut self, node: Node, name: String) {
        if !self
            .deferred_erased_methods
            .iter()
            .any(|(existing, method)| *existing == node && *method == name)
        {
            self.deferred_erased_methods.push((node, name));
        }
    }

    pub(in crate::frontend) fn take_deferred_erased_methods(&mut self) -> Vec<(Node, String)> {
        std::mem::take(&mut self.deferred_erased_methods)
    }

    pub(in crate::frontend) fn definition_index_for_node(&self, node: Node) -> Option<usize> {
        self.definitions
            .iter()
            .position(|definition| definition.node == node)
    }

    pub(in crate::frontend) fn definition_index_for_name(&self, name: &str) -> Option<usize> {
        self.definitions.named(name)
    }

    pub(in crate::frontend) fn definition_name_at(
        &self,
        index: usize,
        node: Node,
    ) -> Option<String> {
        self.definitions
            .get(index)
            .filter(|definition| definition.node == node)
            .map(|definition| definition.name.clone())
    }

    pub(in crate::frontend) fn guaranteed_string_presence(
        &self,
        class_name: &str,
        key: &str,
    ) -> bool {
        if matches!(
            key,
            "constructor"
                | "__defineGetter__"
                | "__defineSetter__"
                | "hasOwnProperty"
                | "__lookupGetter__"
                | "__lookupSetter__"
                | "isPrototypeOf"
                | "propertyIsEnumerable"
                | "toString"
                | "valueOf"
                | "__proto__"
                | "toLocaleString"
        ) {
            return true;
        }
        let mut current = self
            .definitions
            .iter()
            .position(|definition| definition.name == class_name);
        for _ in 0..=self.definitions.len() {
            let Some(index) = current else { return false };
            let definition = &self.definitions[index];
            if !definition.node.is_nil() {
                for member in definition.node.members() {
                    if matches!(
                        member.kind(),
                        SyntaxKind::MethodDeclaration
                            | SyntaxKind::GetAccessor
                            | SyntaxKind::SetAccessor
                            | SyntaxKind::PropertyDeclaration
                    ) && !matches!(
                        member.name().kind(),
                        SyntaxKind::ComputedPropertyName | SyntaxKind::PrivateIdentifier
                    ) && member.name().text() == key
                    {
                        return true;
                    }
                    if member.kind() != SyntaxKind::Constructor {
                        continue;
                    }
                    if member.parameters().iter().any(|parameter| {
                        parameter_property(parameter)
                            && parameter.name().kind() == SyntaxKind::Identifier
                            && parameter.name().text() == key
                    }) {
                        return true;
                    }
                    if member.body().statements().iter().any(|statement| {
                        if statement.kind() != SyntaxKind::ExpressionStatement {
                            return false;
                        }
                        let expression = statement.expression();
                        if expression.kind() != SyntaxKind::BinaryExpression
                            || expression.operator_token().kind() != SyntaxKind::EqualsToken
                        {
                            return false;
                        }
                        let target = expression.left();
                        target.kind() == SyntaxKind::PropertyAccessExpression
                            && target.expression().kind() == SyntaxKind::ThisKeyword
                            && target.name().text() == key
                    }) {
                        return true;
                    }
                }
            }
            current = definition.base;
        }
        false
    }

    pub(in crate::frontend) fn lexical_method_captures(
        &self,
        method: Node,
    ) -> Option<(String, Vec<LexicalCapture>)> {
        self.definitions
            .iter()
            .find(|definition| definition.node == method.parent())
            .map(|definition| (definition.name.clone(), definition.captures.clone()))
    }

    pub(super) fn describe(&self, name: &str) -> String {
        let Some(definition) = self
            .definitions
            .iter()
            .find(|definition| definition.name == name)
        else {
            return name.into();
        };
        let source_name = if definition.node.is_nil() || definition.node.name().is_nil() {
            "<anonymous>"
        } else {
            definition.node.name().text()
        };
        format!("{} ({source_name} in {})", definition.name, definition.file)
    }

    pub(super) fn has_static_methods(&self, name: &str) -> bool {
        let mut current = self
            .definitions
            .iter()
            .position(|definition| definition.name == name);
        for _ in 0..=self.definitions.len() {
            let Some(index) = current else { return false };
            let definition = &self.definitions[index];
            if !definition.node.is_nil()
                && definition.node.members().into_iter().any(|member| {
                    member.kind() == SyntaxKind::MethodDeclaration
                        && member.modifier_flags().intersects(ModifierFlags::STATIC)
                })
            {
                return true;
            }
            current = definition.base;
        }
        false
    }

    pub fn next(&mut self) -> Option<usize> {
        self.pending.pop_front()
    }
    pub fn subclass(&self, child: &str, parent: &str) -> bool {
        self.definition_index_for_name(child)
            .is_some_and(|index| self.subclass_at(index, parent))
    }
    fn subclass_at(&self, child: usize, parent: &str) -> bool {
        let mut index = Some(child);
        for _ in 0..=self.definitions.len() {
            let Some(i) = index else { return false };
            if self.definitions[i].name == parent {
                return true;
            }
            index = self.definitions[i].base;
        }
        false
    }
    /// The instance type of the class a named class extends.
    pub(super) fn base_type(&self, class_name: &str) -> Option<Type> {
        let class = &self.definitions[self.definitions.named(class_name)?];
        class.base.map(|base| self.object(base))
    }

    fn object(&self, index: usize) -> Type {
        Type::Object {
            class_name: self.definitions[index].name.clone(),
        }
    }
    pub fn hierarchy(&self, name: &str) -> bool {
        self.definitions.iter().any(|d| {
            (d.name == name && d.base.is_some())
                || d.base
                    .is_some_and(|base| self.definitions[base].name == name)
        })
    }
}

impl Lowerer<'_> {
    pub(super) fn class_inventory_ready(&self) -> bool {
        self.classes
            .definitions
            .iter()
            .any(|definition| !definition.node.is_nil())
    }

    /// Class layout can ask for a callback slot while the callback's parameter
    /// names the class currently being laid out. Going through the aggregate
    /// type graph treats that cycle as a recursive structural record, even
    /// though the value is only a function whose parameter carries the already
    /// reserved nominal class identity. Resolve the callable ABI directly.
    pub(super) fn class_callback_type(&mut self, node: Node) -> Option<Type> {
        let id = self.checker.get_type_at_location(node);
        (!self
            .checker
            .get_signatures_of_type(id, SignatureKind::CALL)
            .is_empty())
        .then(|| self.function_type(id))
        .flatten()
    }

    pub(super) fn finalize_class_layouts(&mut self) -> Result<(), String> {
        for index in 0..self.classes.definitions.len() {
            let Some(base) = self.classes.definitions[index].base else {
                continue;
            };
            if self.classes.layouts[index].is_none() {
                continue;
            }
            // A derived layout can become reachable before late runtime type
            // linking resolves its base edge. Materialize that base chain now
            // so final prefix reconstruction is independent of discovery order.
            self.layout_class(base)?;
            let inherited = self.classes.layouts[base]
                .as_ref()
                .ok_or_else(|| {
                    format!(
                        "base class layout was not materialized: child={} base={}",
                        self.classes.definitions[index].name, self.classes.definitions[base].name
                    )
                })?
                .fields
                .clone();
            let file = self.classes.definitions[index].file.clone();
            let layout = self.classes.layouts[index]
                .as_mut()
                .expect("checked materialized derived layout");
            for field in &inherited {
                if let Some(existing) = layout.fields.iter().find(|slot| slot.name == field.name)
                    && existing.r#type != field.r#type
                {
                    return Err(format!(
                        "inherited class field layout differs: class={} ({} in {}) field={} declared {:?} inherited {:?}",
                        layout.name,
                        layout.js_name,
                        file,
                        field.name,
                        existing.r#type,
                        field.r#type
                    ));
                }
            }
            let mut own = std::mem::take(&mut layout.fields);
            own.retain(|field| !inherited.iter().any(|base| base.name == field.name));
            layout.fields = inherited;
            layout.fields.extend(own);
        }
        Ok(())
    }

    pub(super) fn inventory_classes(&mut self, files: &[Node]) {
        for file in files {
            let mut definitions = Vec::new();
            fn visit(node: Node, definitions: &mut Vec<(Node, Node)>) {
                if node.kind() == SyntaxKind::ClassDeclaration && !node.name().is_nil() {
                    definitions.push((node, node.name()));
                } else if node.kind() == SyntaxKind::ClassExpression {
                    let binding = if node.parent().kind() == SyntaxKind::VariableDeclaration
                        && node.parent().name().kind() == SyntaxKind::Identifier
                    {
                        node.parent().name()
                    } else if !node.name().is_nil() {
                        node.name()
                    } else {
                        Node::NIL
                    };
                    definitions.push((node, binding));
                }
                node.for_each_child(&mut |child| {
                    visit(child, definitions);
                    false
                });
            }
            visit(*file, &mut definitions);
            for (node, binding) in definitions {
                // Unresolved mixins keep the deferred refusal at application.
                if node.kind() == SyntaxKind::ClassExpression
                    && let Some(heritage) = self.parameter_heritage(node)
                    && self.register_mixin_base(heritage).is_none()
                {
                    continue;
                }
                let symbol = (node.kind() == SyntaxKind::ClassDeclaration
                    && !binding.is_nil()
                    && binding.kind() == SyntaxKind::Identifier)
                    .then(|| self.symbol(binding));
                let index = self.classes.definitions.len();
                let token = Local {
                    id: format!("%g.class.{index}"),
                    name: if !binding.is_nil() && binding.kind() == SyntaxKind::Identifier {
                        binding.text().to_owned()
                    } else {
                        format!("class {index}")
                    },
                    r#type: Type::F64,
                    mutable: false,
                    boxed: false,
                };
                let token = (node.kind() == SyntaxKind::ClassDeclaration
                    && node.parent().kind() == SyntaxKind::SourceFile)
                    .then_some(token);
                if let Some(token) = &token {
                    let loc = self.loc(node);
                    self.globals.push(ir::Global {
                        id: token.id.clone(),
                        name: token.name.clone(),
                        r#type: Type::F64,
                        mutable: false,
                        loc,
                    });
                }
                if let Some(symbol) = symbol.filter(|symbol| *symbol != 0) {
                    self.classes.symbols.insert(symbol, index);
                }
                let ty = self.checker.get_type_at_location(node);
                let class_symbol = self.checker.ty(ty).symbol().0;
                if class_symbol != 0 {
                    self.classes.symbols.insert(class_symbol, index);
                }
                if node.kind() == SyntaxKind::ClassDeclaration
                    && !node.name().is_nil()
                    && node.name().kind() == SyntaxKind::Identifier
                {
                    let inner = self.symbol(node.name());
                    if inner != 0 {
                        self.classes.symbols.insert(inner, index);
                    }
                }
                self.classes.definitions.push(Definition {
                    node,
                    name: format!("native_class_{index}"),
                    file: source_file_info(*file).file_name.to_string(),
                    base: None,
                    resolved: false,
                    resolving: false,
                    signature: None,
                    token,
                    captures: Vec::new(),
                });
                self.classes.layouts.push(None);
            }
        }
        fn prototype_assignments(node: Node, assignments: &mut Vec<Node>) {
            if node.kind() == SyntaxKind::BinaryExpression
                && node.operator_token().kind() == SyntaxKind::EqualsToken
            {
                let left = node.left();
                if left.kind() == SyntaxKind::PropertyAccessExpression {
                    let prototype = primitives::primitive_source(left.expression());
                    if prototype.kind() == SyntaxKind::PropertyAccessExpression
                        && prototype.name().text() == "prototype"
                        && prototype.expression().kind() == SyntaxKind::Identifier
                    {
                        assignments.push(node);
                    }
                }
            }
            node.for_each_child(&mut |child| {
                prototype_assignments(child, assignments);
                false
            });
        }
        let mut assignments = Vec::new();
        for file in files {
            prototype_assignments(*file, &mut assignments);
        }
        for assignment in assignments {
            let left = assignment.left();
            let class = primitives::primitive_source(left.expression()).expression();
            let mut owners = self.class_symbol(class).into_iter().collect::<Vec<_>>();
            if class.kind() == SyntaxKind::Identifier {
                let named = self
                    .classes
                    .definitions
                    .iter()
                    .enumerate()
                    .filter(|(_, definition)| {
                        !definition.node.is_nil()
                            && !definition.node.name().is_nil()
                            && definition.node.name().text() == class.text()
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                if let [index] = named.as_slice()
                    && !owners.contains(index)
                {
                    // Transpiled class factories commonly return a named
                    // local class into a same-spelled outer `var`, then attach
                    // prototype data through that alias. A unique lexical
                    // class name proves both spellings share the returned
                    // identity even when the JS checker keeps two symbols.
                    owners.push(*index);
                }
            }
            for index in owners {
                let name = left.name().text().to_string();
                self.classes
                    .prototype_names
                    .entry(name.clone())
                    .or_default()
                    .push(index);
                self.classes
                    .prototype_fields
                    .insert((index, name), assignment);
            }
        }
    }

    pub(super) fn ensure_exception_classes(&mut self, site: Node) -> Result<(), String> {
        // Use the bundled declaration directly: a lexical class named Error
        // must not replace the runtime error hierarchy at the catch boundary.
        for file in program::source_files() {
            if !source_file_info(file).file_name.ends_with("/lib.es5.d.ts") {
                continue;
            }
            for statement in file.statements() {
                if statement.kind() != SyntaxKind::VariableStatement {
                    continue;
                }
                for declaration in statement.declaration_list().declarations().nodes() {
                    if declaration.name().kind() == SyntaxKind::Identifier
                        && declaration.name().text() == "Error"
                    {
                        let symbol = self
                            .checker
                            .get_symbol_at_location(declaration.name(), false);
                        if self.builtin_class(symbol.0).is_some() {
                            return Ok(());
                        }
                    }
                }
            }
        }
        Err(self.refuse(site, "catch payloads require native Error declarations"))
    }

    fn builtin_class(&mut self, symbol: u32) -> Option<usize> {
        if let Some(index) = self.classes.symbols.get(&symbol) {
            return Some(*index);
        }
        if symbol == 0 {
            return None;
        }
        let info = self.checker.sym(SymbolId(symbol));
        let name = info.name.to_string();
        if self.standard_event_emitter(symbol) {
            let index = self.event_emitter_class(info.value_declaration);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if self.standard_async_resource(symbol) {
            let site = (!info.value_declaration.is_nil())
                .then_some(info.value_declaration)
                .or_else(|| {
                    info.declarations
                        .iter()
                        .copied()
                        .find(|node| !node.is_nil())
                })
                .expect("standard AsyncResource declaration");
            let index = self.async_resource_class(site);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if self.standard_dom_event(symbol) {
            let site = (!info.value_declaration.is_nil())
                .then_some(info.value_declaration)
                .or_else(|| {
                    info.declarations
                        .iter()
                        .copied()
                        .find(|node| !node.is_nil())
                })
                .expect("standard Event declaration");
            let index = self.dom_event_class(site);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if self.standard_event_target(symbol) {
            let site = (!info.value_declaration.is_nil())
                .then_some(info.value_declaration)
                .or_else(|| {
                    info.declarations
                        .iter()
                        .copied()
                        .find(|node| !node.is_nil())
                })
                .expect("standard EventTarget declaration");
            let index = self.event_target_class(site);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if let Some(class) = self.standard_node_stream(symbol) {
            let site = (!info.value_declaration.is_nil())
                .then_some(info.value_declaration)
                .or_else(|| {
                    info.declarations
                        .iter()
                        .copied()
                        .find(|node| !node.is_nil())
                })
                .expect("standard stream declaration");
            let index = self.node_stream_class(site, class);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if self.standard_weak_set(symbol) {
            let index = self.weak_set_class(info.value_declaration);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if matches!(name.as_str(), "Number" | "String" | "Boolean")
            && self.primitive_symbol(symbol, &name, None)
        {
            let site = self.checker.sym(SymbolId(symbol)).value_declaration;
            let index = self.boxed_class(&name);
            self.private_table_constructor(site)
                .expect("internal boxed storage constructor");
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if self.standard_async_context(symbol) || self.standard_weak_map(symbol) {
            let weak = self.standard_weak_map(symbol);
            let class_name = if weak {
                weak_maps::CLASS
            } else {
                async_context::CLASS
            };
            let index = self
                .classes
                .definitions
                .iter()
                .position(|d| d.name == class_name)
                .unwrap_or_else(|| {
                    let index = self.classes.definitions.len();
                    self.classes.definitions.push(Definition {
                        node: Node::NIL,
                        name: class_name.into(),
                        file: "<builtin>".into(),
                        base: None,
                        resolved: true,
                        resolving: false,
                        signature: None,
                        token: None,
                        captures: Vec::new(),
                    });
                    self.classes.layouts.push(Some(ir::Class {
                        name: class_name.into(),
                        js_name: if weak { "WeakMap" } else { "AsyncLocalStorage" }.into(),
                        runtime: false,
                        base: None,
                        fields: if weak {
                            vec![]
                        } else {
                            vec![ir::Field {
                                name: async_context::HANDLE.into(),
                                r#type: Type::Dyn,
                            }]
                        },
                        captures: vec![],
                        methods: vec![],
                        symbol_methods: vec![],
                        symbol_brand: None,
                        static_names: vec![],
                        method_names: if weak {
                            vec!["get".into(), "set".into(), "has".into(), "delete".into()]
                        } else {
                            vec!["run".into(), "getStore".into()]
                        },
                        loc: Loc {
                            file: "<builtin>".into(),
                            start: 0,
                            end: 0,
                        },
                    }));
                    index
                });
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if matches!(name.as_str(), "TextEncoder" | "TextDecoder")
            && self.standard_codec_symbol(symbol).is_some()
        {
            let index = self.codec_class(&name);
            self.classes.symbols.insert(symbol, index);
            return Some(index);
        }
        if !matches!(
            name.as_str(),
            "Error"
                | "EvalError"
                | "RangeError"
                | "ReferenceError"
                | "SyntaxError"
                | "TypeError"
                | "URIError"
                | "DOMException"
                | "AggregateError"
                | "SuppressedError"
        ) || !info.declarations.iter().any(|n| {
            if n.is_nil() {
                return false;
            }
            let file = &source_file_info(get_source_file_of_node(*n)).file_name;
            if name == "DOMException" {
                file.ends_with("/lib.dom.d.ts")
                    || file.ends_with("/lib.webworker.d.ts")
                    || file.ends_with("/@types/node/web-globals/domexception.d.ts")
                    || (file.contains("/bun-types/") && file.ends_with("/globals.d.ts"))
            } else if name == "SuppressedError" {
                file.ends_with("/lib.esnext.disposable.d.ts")
                    || file.ends_with("/lib.es2026.disposable.d.ts")
            } else if name == "AggregateError" {
                file.ends_with("/lib.es2021.promise.d.ts")
                    || file.ends_with("/lib.es2022.error.d.ts")
            } else {
                file.ends_with("/lib.es5.d.ts")
            }
        }) {
            return None;
        }
        // Install the complete builtin prefix once. Source recognition still
        // requires declaration identity; a user-defined Error is never ambient.
        for builtin in [
            "Error",
            "EvalError",
            "RangeError",
            "ReferenceError",
            "SyntaxError",
            "TypeError",
            "URIError",
            "DOMException",
            "AggregateError",
            "SuppressedError",
        ] {
            let ir_name = format!("%{builtin}");
            if self.classes.definitions.iter().any(|d| d.name == ir_name) {
                continue;
            }
            let base = if builtin == "Error" {
                None
            } else {
                self.classes
                    .definitions
                    .iter()
                    .position(|d| d.name == "%Error")
            };
            self.classes.definitions.push(Definition {
                node: Node::NIL,
                name: ir_name.clone(),
                file: "<builtin>".into(),
                base,
                resolved: true,
                resolving: false,
                signature: None,
                token: None,
                captures: Vec::new(),
            });
            let base_name = base.map(|i| self.classes.definitions[i].name.clone());
            self.classes.layouts.push(Some(ir::Class {
                name: ir_name,
                js_name: builtin.into(),
                runtime: true,
                base: base_name,
                fields: ir::error_fields(),
                captures: vec![],
                methods: vec![],
                symbol_methods: vec![],
                symbol_brand: None,
                static_names: vec![],
                method_names: vec![],
                loc: Loc {
                    file: "<builtin>".into(),
                    start: 0,
                    end: 0,
                },
            }));
        }
        let index = self
            .classes
            .definitions
            .iter()
            .position(|d| d.name == format!("%{name}"))?;
        self.classes.symbols.insert(symbol, index);
        Some(index)
    }

    pub(in crate::frontend) fn class_symbol(&mut self, node: Node) -> Option<usize> {
        // Some JS projects omit the disposable lib. The host constructor
        // is still present, but a lexical binding always takes precedence.
        if node.kind() == SyntaxKind::Identifier
            && node.text() == "SuppressedError"
            && parameter_abi::is_javascript(node)
            && self.symbol(node) == 0
        {
            self.ensure_exception_classes(node).ok()?;
            return self
                .classes
                .definitions
                .iter()
                .position(|d| d.name == "%SuppressedError");
        }
        // Plain JS may have no DOM declarations. Resolve only unshadowed
        // builtins, without registering the shared missing-symbol ID.
        if node.kind() == SyntaxKind::Identifier
            && matches!(node.text(), "TextEncoder" | "TextDecoder")
            && parameter_abi::is_javascript(node)
            && self.symbol(node) == 0
        {
            return Some(self.codec_class(node.text()));
        }
        // `const { TextDecoder } = require("util")` names the same classes.
        let native = self.native_symbol(node);
        if let Some(("util", member)) = self
            .native_functions
            .get(&native)
            .map(|(module, member)| (*module, member.as_str()))
            && matches!(member, "TextEncoder" | "TextDecoder")
        {
            let name = member.to_owned();
            return Some(self.codec_class(&name));
        }
        if let Some((module @ ("http" | "https"), "Agent")) = self
            .native_functions
            .get(&native)
            .map(|(module, member)| (*module, member.as_str()))
        {
            return Some(self.node_http_agent_class(node, module == "https"));
        }
        let identity = if node.kind() == SyntaxKind::PropertyAccessExpression
            && (self.module_namespace(node.expression())
                || self.commonjs_namespace_alias(node.expression()))
        {
            node.name()
        } else {
            node
        };
        let symbol = self.symbol(identity);
        if let Some(index) = self.builtin_class(symbol) {
            return Some(index);
        }
        let ty = self.checker.get_type_at_location(node);
        let symbol = self.checker.ty(ty).symbol().0;
        self.builtin_class(symbol)
    }

    fn commonjs_wrapped_default_class(&mut self, node: Node) -> Option<usize> {
        if node.kind() != SyntaxKind::PropertyAccessExpression || node.name().text() != "default" {
            return None;
        }
        let (statements, exports) = match self.commonjs_namespace_require_file(node.expression()) {
            Some(file) => (
                file.statements().into_iter().collect::<Vec<_>>(),
                "exports".to_owned(),
            ),
            None => self.bundled_module_body(node.expression())?,
        };
        for statement in statements.into_iter().rev() {
            if statement.kind() != SyntaxKind::ExpressionStatement {
                continue;
            }
            let assignment = statement.expression();
            if assignment.kind() != SyntaxKind::BinaryExpression
                || assignment.operator_token().kind() != SyntaxKind::EqualsToken
                || assignment.left().kind() != SyntaxKind::PropertyAccessExpression
                || assignment.left().name().text() != "default"
                || assignment.left().expression().kind() != SyntaxKind::Identifier
                || assignment.left().expression().text() != exports
            {
                continue;
            }
            return self.class_symbol(assignment.right());
        }
        None
    }

    /// The statements and `exports` name of an esbuild lazy module reached
    /// through `require_x()`, or through a variable holding that call:
    /// `var require_x = __commonJS({ "x.js"(exports2, module2) { ... } })`.
    fn bundled_module_body(&mut self, receiver: Node) -> Option<(Vec<Node>, String)> {
        let initializer = |this: &mut Self, identifier: Node| -> Option<Node> {
            if identifier.kind() != SyntaxKind::Identifier {
                return None;
            }
            let symbol = this.symbol(identifier);
            if symbol == 0 {
                return None;
            }
            let declaration = this.checker.sym(SymbolId(symbol)).value_declaration;
            if declaration.is_nil()
                || declaration.kind() != SyntaxKind::VariableDeclaration
                || declaration.initializer().is_nil()
            {
                return None;
            }
            Some(primitives::primitive_source(declaration.initializer()))
        };
        let call = if receiver.kind() == SyntaxKind::Identifier {
            initializer(self, receiver)?
        } else {
            receiver
        };
        let factory = self.bundled_module_factory(call)?;
        let exports = factory.parameters().into_iter().next()?.name();
        Some((
            factory.body().statements().into_iter().collect(),
            exports.text().to_owned(),
        ))
    }

    /// The function that evaluates the lazy module a `require_x()` call reads.
    fn bundled_module_factory(&mut self, call: Node) -> Option<Node> {
        if call.kind() != SyntaxKind::CallExpression
            || !call.arguments().is_empty()
            || call.expression().kind() != SyntaxKind::Identifier
        {
            return None;
        }
        let symbol = self.symbol(call.expression());
        if symbol == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if declaration.is_nil()
            || declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.initializer().is_nil()
        {
            return None;
        }
        let wrapper = primitives::primitive_source(declaration.initializer());
        if wrapper.kind() != SyntaxKind::CallExpression
            || wrapper.expression().kind() != SyntaxKind::Identifier
            || wrapper.expression().text() != "__commonJS"
        {
            return None;
        }
        let modules = wrapper.arguments().into_iter().next()?;
        if modules.kind() != SyntaxKind::ObjectLiteralExpression {
            return None;
        }
        let properties = modules.properties().into_iter().collect::<Vec<_>>();
        let [factory] = properties.as_slice() else {
            return None;
        };
        (factory.kind() == SyntaxKind::MethodDeclaration && !factory.body().is_nil())
            .then_some(*factory)
    }

    /// Resolve a constructor-producing expression through the instance type
    /// of its construct signature. `typeof C` is often represented by a
    /// separate `CConstructor` interface whose own symbol is not the class
    /// identity, while constructing it still returns the exact `C` instance.
    fn effectful_heritage_class(&mut self, node: Node) -> Option<usize> {
        if let Some(index) = self.native_stream_heritage(node) {
            return Some(index);
        }
        let ty = self.checker.get_type_at_location(node);
        if let Some(index) = self.constructed_class(ty) {
            return Some(index);
        }

        if node.kind() != SyntaxKind::CallExpression
            || !node.arguments().is_empty()
            || node.expression().kind() != SyntaxKind::Identifier
        {
            return None;
        }
        let callee = self.symbol(node.expression());
        if callee == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(callee)).value_declaration;
        if declaration.kind() != SyntaxKind::FunctionDeclaration
            || !declaration.parameters().is_empty()
            || declaration.body().is_nil()
        {
            return None;
        }
        let statements = declaration.body().statements();
        if statements.is_empty()
            || statements.get(statements.len() - 1).kind() != SyntaxKind::ReturnStatement
        {
            return None;
        }
        fn returns(node: Node, values: &mut Vec<Node>) {
            if node.kind() == SyntaxKind::ReturnStatement {
                if !node.expression().is_nil() {
                    values.push(node.expression());
                }
                return;
            }
            if matches!(
                node.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
                    | SyntaxKind::ClassDeclaration
                    | SyntaxKind::ClassExpression
            ) {
                return;
            }
            node.for_each_child(&mut |child| {
                returns(child, values);
                false
            });
        }
        let mut values = Vec::new();
        declaration.body().for_each_child(&mut |child| {
            returns(child, &mut values);
            false
        });
        if values.is_empty() {
            return None;
        }
        let mut identity = None;
        for value in values {
            let index = if let Some(index) = self.class_symbol(value) {
                index
            } else if self.is_proxy_new(value) {
                let target = value.arguments().into_iter().next()?;
                self.class_symbol(target)?
            } else {
                return None;
            };
            if identity.is_some_and(|existing| existing != index) {
                return None;
            }
            identity = Some(index);
        }
        identity
    }

    /// Prove the native parent of an empty class factory whose JavaScript
    /// heritage is `optional.Parent ?? Object`. The subclass may use the
    /// represented parent layout only when every construction is guarded by
    /// that same optional property and every direct explicit caller supplies
    /// one identical native class.
    pub(super) fn guarded_optional_class_heritage(
        &mut self,
        class: Node,
        expression: Node,
    ) -> Option<usize> {
        if expression.kind() != SyntaxKind::Identifier || !class.members().is_empty() {
            return None;
        }
        let symbol = self.symbol(expression);
        if symbol == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.initializer().is_nil()
        {
            return None;
        }
        let initializer = primitives::primitive_source(declaration.initializer());
        if initializer.kind() != SyntaxKind::BinaryExpression
            || initializer.operator_token().kind() != SyntaxKind::QuestionQuestionToken
            || !self.standard_object(initializer.right())
        {
            return None;
        }
        let candidate = primitives::primitive_source(initializer.left());
        if candidate.kind() != SyntaxKind::PropertyAccessExpression {
            return None;
        }

        let mut owner = class.parent();
        while !owner.is_nil()
            && !matches!(
                owner.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
            )
        {
            owner = owner.parent();
        }
        if owner.is_nil() || owner.name().is_nil() {
            return None;
        }
        let function_symbol = self.symbol(owner.name());
        let options_symbol = self.symbol(candidate.expression());
        let options_index = owner.parameters().into_iter().position(|param| {
            param.name().kind() == SyntaxKind::Identifier
                && self.symbol(param.name()) == options_symbol
        })?;
        let class_symbol = self.symbol(class.name());
        if function_symbol == 0 || class_symbol == 0 {
            return None;
        }

        fn collect(node: Node, kind: SyntaxKind, output: &mut Vec<Node>) {
            if node.kind() == kind {
                output.push(node);
            }
            node.for_each_child(&mut |child| {
                collect(child, kind, output);
                false
            });
        }
        let same_guard = |this: &mut Lowerer<'_>, guard: Node| {
            let guard = primitives::primitive_source(guard);
            guard.kind() == SyntaxKind::PropertyAccessExpression
                && guard.name().text() == candidate.name().text()
                && this.symbol(guard.expression()) == this.symbol(candidate.expression())
        };

        let mut constructions = Vec::new();
        collect(owner.body(), SyntaxKind::NewExpression, &mut constructions);
        let constructions = constructions
            .into_iter()
            .filter(|construction| self.symbol(construction.expression()) == class_symbol)
            .collect::<Vec<_>>();
        // A construction helper can receive the class by argument. Prove
        // that its parameter is used exclusively as a new-expression target.
        let mut constructions = constructions;
        let mut helper_calls = Vec::new();
        collect(owner.body(), SyntaxKind::CallExpression, &mut helper_calls);
        for call in helper_calls {
            for (position, argument) in call.arguments().into_iter().enumerate() {
                if argument.kind() != SyntaxKind::Identifier
                    || self.symbol(argument) != class_symbol
                {
                    continue;
                }
                let target = call.expression();
                if position == 0
                    && target.kind() == SyntaxKind::PropertyAccessExpression
                    && self.standard_object(target.expression())
                    && target.name().text() == "defineProperty"
                    && call.arguments().into_iter().nth(1).is_some_and(|key| {
                        key.kind() == SyntaxKind::StringLiteral && key.text() == "name"
                    })
                {
                    continue;
                }
                let callee = self.symbol(target);
                if callee == 0 {
                    return None;
                }
                let helper = self.checker.sym(SymbolId(callee)).value_declaration;
                if helper.kind() != SyntaxKind::FunctionDeclaration || helper.body().is_nil() {
                    return None;
                }
                let parameter = helper.parameters().into_iter().nth(position)?;
                let param = self.symbol(parameter.name());
                if param == 0 {
                    return None;
                }
                let mut identifiers = Vec::new();
                collect(helper.body(), SyntaxKind::Identifier, &mut identifiers);
                let mut used = false;
                for identifier in identifiers {
                    if self.symbol(identifier) != param {
                        continue;
                    }
                    if identifier.parent().kind() != SyntaxKind::NewExpression
                        || identifier.parent().expression() != identifier
                    {
                        return None;
                    }
                    used = true;
                }
                if used {
                    constructions.push(call);
                }
            }
        }
        if constructions.is_empty()
            || constructions.into_iter().any(|construction| {
                let mut child = construction;
                let mut parent = construction.parent();
                while !parent.is_nil() && parent != owner {
                    if parent.kind() == SyntaxKind::ConditionalExpression
                        && parent.when_true() == child
                        && same_guard(self, parent.condition())
                    {
                        return false;
                    }
                    child = parent;
                    parent = parent.parent();
                }
                true
            })
        {
            return None;
        }

        let mut calls = Vec::new();
        for file in program::source_files() {
            if !is_declaration(&source_file_info(file).file_name) {
                collect(file, SyntaxKind::CallExpression, &mut calls);
            }
        }
        let mut parent = None;
        let mut found_call = false;
        for call in calls {
            let mut target = primitives::primitive_source(call.expression());
            while target.kind() == SyntaxKind::BinaryExpression
                && target.operator_token().kind() == SyntaxKind::CommaToken
            {
                target = primitives::primitive_source(target.right());
            }
            if self.symbol(target) != function_symbol
                && !(target.kind() == SyntaxKind::PropertyAccessExpression
                    && target.name().text() == owner.name().text()
                    && self.commonjs_namespace_require_file(target.expression())
                        == Some(get_source_file_of_node(owner)))
            {
                continue;
            }
            found_call = true;
            let arguments = call.arguments().into_iter().collect::<Vec<_>>();
            let Some(params) = arguments.get(options_index).copied() else {
                continue;
            };
            if matches!(params.kind(), SyntaxKind::Identifier if params.text() == "undefined") {
                continue;
            }
            if params.kind() != SyntaxKind::ObjectLiteralExpression {
                return None;
            }
            let Some(value) = params.properties().into_iter().find_map(|property| {
                (property.kind() == SyntaxKind::PropertyAssignment
                    && property.name().text() == candidate.name().text())
                .then(|| property.initializer())
            }) else {
                continue;
            };
            let class = self.class_symbol(value)?;
            if parent.is_some_and(|previous| previous != class) {
                return None;
            }
            parent = Some(class);
        }
        if !found_call {
            return None;
        }
        parent
    }

    pub(in crate::frontend) fn class_may_replace_instance(&self, name: &str) -> bool {
        self.classes.definitions.iter().any(|definition| {
            definition.name == name
                && definition.base.is_none()
                && !definition.node.is_nil()
                && parameter_abi::is_javascript(definition.node)
                && definition.node.members().into_iter().any(|member| {
                    member.kind() == SyntaxKind::Constructor
                        && !member.body().is_nil()
                        && constructors::has_value_return(member.body())
                })
        })
    }

    pub(in crate::frontend) fn source_class_name(&mut self, node: Node) -> Option<String> {
        let index = self.class_symbol(node)?;
        Some(self.classes.definitions[index].name.clone())
    }

    /// Resolve a source constructor from its declaration identity even when a
    /// JavaScript package's published declarations make the checker's value
    /// type `any`. This is deliberately declaration-based: equal spellings in
    /// another scope or module cannot select the wrong native class.
    pub(in crate::frontend) fn source_constructed_class_name(
        &mut self,
        constructor: Node,
    ) -> Option<String> {
        if constructor.kind() == SyntaxKind::Identifier {
            let local = self.checker.get_symbol_at_location(constructor, false);
            if local.0 != 0 {
                let info = self.checker.sym(local);
                let declaration = if !info.value_declaration.is_nil() {
                    info.value_declaration
                } else {
                    info.declarations
                        .iter()
                        .copied()
                        .find(|declaration| {
                            !declaration.is_nil()
                                && declaration.kind() == SyntaxKind::BindingElement
                        })
                        .unwrap_or(Node::NIL)
                };
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::BindingElement
                    && declaration.parent().kind() == SyntaxKind::ObjectBindingPattern
                    && declaration.parent().parent().kind() == SyntaxKind::VariableDeclaration
                {
                    let initializer = declaration.parent().parent().initializer();
                    // A for-of binding gets its value from the iterator and
                    // has no initializer to inspect for a require() call.
                    if !initializer.is_nil()
                        && initializer.kind() == SyntaxKind::CallExpression
                        && initializer.expression().kind() == SyntaxKind::Identifier
                        && initializer.expression().text() == "require"
                    {
                        let arguments = initializer.arguments().into_iter().collect::<Vec<_>>();
                        if let [specifier] = arguments.as_slice()
                            && specifier.kind() == SyntaxKind::StringLiteral
                        {
                            let specifier = specifier.text();
                            let member = declaration.property_name_or_name().text();
                            let class = match (specifier, member) {
                                ("console" | "node:console", "Console") => {
                                    Some(node_console::CLASS)
                                }
                                (module, member) => node_streams::exported(module, member),
                            };
                            if let Some(class) = class {
                                return Some(class.into());
                            }
                        }
                    }
                }
            }
        }
        let native = self.native_symbol(constructor);
        if let Some((module, member)) = self.native_functions.get(&native) {
            let class = match (*module, member.as_str()) {
                ("console", "Console") => Some(node_console::CLASS),
                (module, member) => node_streams::exported(module, member),
            };
            if let Some(class) = class {
                return Some(class.into());
            }
        }
        if let Some(name) = self.source_class_name(constructor) {
            return Some(name);
        }
        let identity = if constructor.kind() == SyntaxKind::PropertyAccessExpression {
            constructor.name()
        } else {
            constructor
        };
        let symbol = self.symbol(identity);
        if symbol == 0 {
            return None;
        }
        let mut declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if !declaration.is_nil()
            && declaration.kind() == SyntaxKind::Identifier
            && matches!(
                declaration.parent().kind(),
                SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
            )
        {
            declaration = declaration.parent();
        } else if !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && !declaration.initializer().is_nil()
            && declaration.initializer().kind() == SyntaxKind::ClassExpression
        {
            declaration = declaration.initializer();
        }
        // Builtin class definitions have no source node: a nil declaration
        // (`URL` destructured from `require('node:url')`) must not match the
        // first of them (an EventEmitter registered by another module).
        if !declaration.is_nil()
            && let Some(index) = self
                .classes
                .definitions
                .iter()
                .position(|definition| definition.node == declaration)
        {
            return Some(self.classes.definitions[index].name.clone());
        }
        // A package can bind the implementation identifier to its published
        // `.d.ts` declaration. Match back to the implementation only when the
        // constructor spelling is unique in that exact source module.
        if identity.kind() != SyntaxKind::Identifier {
            return None;
        }
        let file = source_file_info(get_source_file_of_node(identity))
            .file_name
            .clone();
        let mut candidates = self.classes.definitions.iter().filter(|definition| {
            definition.file == file
                && !definition.node.is_nil()
                && !definition.node.name().is_nil()
                && definition.node.name().text() == identity.text()
        });
        let selected = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        Some(selected.name.clone())
    }

    /// Whether `symbol` is the variable of `var path = require("path")` in a
    /// function. The checker takes it for an alias of the module.
    pub(super) fn required_variable(&self, symbol: u32) -> bool {
        self.commonjs.local_symbols.contains(&symbol)
            && self
                .checker
                .sym(SymbolId(symbol))
                .value_declaration
                .is_nil()
    }

    /// Where the variable, function or class that `symbol` names is declared.
    fn binding_declaration(&self, symbol: u32) -> Node {
        let info = self.checker.sym(SymbolId(symbol));
        match info.declarations[..] {
            [declaration] if self.required_variable(symbol) => declaration,
            _ => info.value_declaration,
        }
    }

    fn resolve_class(&mut self, index: usize) -> Result<(), String> {
        let file = std::mem::replace(&mut self.file, self.classes.definitions[index].file.clone());
        let result = self.resolve_class_inner(index);
        self.file = file;
        self.classes.definitions[index].resolving = false;
        result
    }

    /// `var Base; ... Base = class {}` (bundlers' lazy module initializers):
    /// a JavaScript binding written exactly once, by a class expression,
    /// names that class.
    fn assigned_class_heritage(&mut self, expression: Node) -> Option<usize> {
        if expression.kind() != SyntaxKind::Identifier {
            return None;
        }
        let symbol = self.symbol(expression);
        if symbol == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if declaration.is_nil()
            || declaration.kind() != SyntaxKind::VariableDeclaration
            || !declaration.initializer().is_nil()
            || !parameter_abi::is_javascript(declaration)
        {
            return None;
        }
        let [Some(mut value)] = self.binding_writes(declaration, symbol)[..] else {
            return None;
        };
        while value.kind() == SyntaxKind::ParenthesizedExpression {
            value = value.expression();
        }
        (value.kind() == SyntaxKind::ClassExpression)
            .then(|| self.classes.definition_index_for_node(value))
            .flatten()
    }

    /// `X = class {}` for a JavaScript `var X` without initializer: later
    /// reads go through the binding's dynamic value.
    fn lazily_assigned_class(&mut self, node: Node) -> bool {
        let mut value = node;
        while value.parent().kind() == SyntaxKind::ParenthesizedExpression {
            value = value.parent();
        }
        let assignment = value.parent();
        if assignment.kind() != SyntaxKind::BinaryExpression
            || assignment.operator_token().kind() != SyntaxKind::EqualsToken
            || assignment.right() != value
            || assignment.left().kind() != SyntaxKind::Identifier
        {
            return false;
        }
        let symbol = self.symbol(assignment.left());
        if symbol == 0 {
            return false;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && declaration.initializer().is_nil()
            && parameter_abi::is_javascript(declaration)
    }

    /// A JavaScript subclass of a host constructor that has no native instance
    /// layout. The class and its prototype chain are real; constructing it is
    /// refused at run time.
    fn host_prototype_base(&mut self, class: Node) -> Option<Node> {
        if !parameter_abi::is_javascript(class) {
            return None;
        }
        let clause = class
            .heritage_clauses()
            .nodes()
            .into_iter()
            .find(|clause| clause.token() == SyntaxKind::ExtendsKeyword)?;
        let base = clause.types().nodes().into_iter().next()?.expression();
        if base.kind() != SyntaxKind::Identifier {
            return None;
        }
        let host = self.guarded_host_constructor(base).unwrap_or(base);
        let symbol = self.symbol(host);
        if !self.ambient_reference(symbol)
            || !matches!(
                host.text(),
                "Array"
                    | "ReadableStream"
                    | "Blob"
                    | "URLSearchParams"
                    | "File"
                    | "URL"
                    | "MessagePort"
                    | "Response"
                    | "Headers"
                    | "FormData"
                    | "Request"
            )
        {
            return None;
        }
        class
            .members()
            .into_iter()
            .all(|member| {
                member.kind() == SyntaxKind::Constructor || !static_methods::reads_super(member)
            })
            .then_some(base)
    }

    /// `Host` where `node` names `typeof Host === "function" ? Host : ...`.
    fn guarded_host_constructor(&mut self, node: Node) -> Option<Node> {
        let symbol = self.symbol(node);
        if symbol == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if declaration.is_nil() || declaration.kind() != SyntaxKind::VariableDeclaration {
            return None;
        }
        let value = self.sole_value(declaration, symbol)?;
        if value.kind() != SyntaxKind::ConditionalExpression {
            return None;
        }
        let host = value.when_true();
        let guard = value.condition();
        (host.kind() == SyntaxKind::Identifier
            && guard.kind() == SyntaxKind::BinaryExpression
            && guard.operator_token().kind() == SyntaxKind::EqualsEqualsEqualsToken
            && guard.left().kind() == SyntaxKind::TypeOfExpression
            && guard.right().kind() == SyntaxKind::StringLiteral
            && guard.right().text() == "function"
            && self.symbol(guard.left().expression()) == self.symbol(host))
        .then_some(host)
    }

    /// Links a class prototype to the prototype of its host constructor.
    pub(super) fn link_host_base(
        &mut self,
        node: Node,
        base: Node,
        class: Expr,
    ) -> Result<Stmt, String> {
        let class = self.coerce(class, Type::Dyn, node)?;
        let parent = self.expected_expression(base, Type::Dyn)?;
        let loc = self.loc(node);
        let key = Expr::StrLit {
            value: "prototype".into(),
            r#type: Type::String,
            loc: loc.clone(),
        };
        let link = |object: Expr, prototype: Expr| Expr::Intrinsic {
            name: "object.setPrototype".into(),
            args: vec![object, prototype],
            r#type: Type::Dyn,
            loc: loc.clone(),
        };
        let prototypes = link(
            self.dynamic_get(node, class.clone(), key.clone()),
            self.dynamic_get(base, parent.clone(), key),
        );
        Ok(Stmt::Expression {
            expr: Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: prototypes,
                    loc: loc.clone(),
                }],
                result: Box::new(link(class, parent)),
                r#type: Type::Dyn,
                loc: loc.clone(),
            },
            loc,
        })
    }

    fn resolve_class_inner(&mut self, index: usize) -> Result<(), String> {
        let definition = self.classes.definitions[index].clone();
        if definition.resolved {
            return Ok(());
        }
        if definition.resolving {
            return Err(self.refuse(definition.node, "cyclic class inheritance is not ported"));
        }
        self.classes.definitions[index].resolving = true;
        let node = definition.node;
        if node.modifier_flags().intersects(ModifierFlags::AMBIENT)
            || node
                .modifiers()
                .nodes()
                .into_iter()
                .any(|m| m.kind() == SyntaxKind::Decorator)
        {
            return Err(self.refuse(node, "only concrete undecorated classes are ported"));
        }
        let mut base = None;
        for clause in node.heritage_clauses().nodes() {
            if clause.token() != SyntaxKind::ExtendsKeyword {
                continue;
            }
            let types = clause.types().nodes().into_iter().collect::<Vec<_>>();
            if types.len() != 1 {
                return Err(self.refuse(node, "one class base is required"));
            }
            let expression = types[0].expression();
            let lexical_heritage = matches!(
                expression.kind(),
                SyntaxKind::Identifier | SyntaxKind::ThisKeyword
            ) || (expression.kind() == SyntaxKind::PropertyAccessExpression
                && (self.module_namespace(expression.expression())
                    || self.commonjs_namespace_alias(expression.expression())));
            // A loop variable over listed classes lays out on their common
            // ancestor; the iteration's class becomes the runtime parent.
            let heritage = self
                .collection_base_heritage(expression)
                .or_else(|| self.loop_class_heritage(expression))
                .or_else(|| {
                    (expression.kind() == SyntaxKind::Identifier)
                        .then(|| self.native_binding_class(expression))
                        .flatten()
                })
                .or_else(|| self.class_symbol(expression))
                .or_else(|| self.native_member_class(expression))
                .or_else(|| self.assigned_class_heritage(expression))
                .or_else(|| self.commonjs_wrapped_default_class(expression))
                .or_else(|| self.effectful_heritage_class(expression))
                .or_else(|| self.guarded_optional_class_heritage(node, expression))
                .or_else(|| self.origin_class(expression));
            if heritage.is_none() && self.host_prototype_base(node).is_some() {
                continue;
            }
            let heritage = heritage.or_else(|| self.function_base_class(expression));
            let heritage = heritage.ok_or_else(|| {
                if lexical_heritage {
                    self.refuse(expression, "class heritage has no native identity")
                } else {
                    self.refuse(
                        expression,
                        "effectful class heritage has no exact native identity",
                    )
                }
            })?;
            base = Some(heritage);
        }
        if let Some(base) = base {
            if boxed::kind(&self.classes.definitions[base].name).is_some() {
                return Err(self.refuse(node, "boxed primitive subclassing is not ported"));
            }
            if self.classes.definitions[base].name == weak_maps::CLASS {
                return Err(self.refuse(node, "WeakMap subclassing is not ported"));
            }
            if self.classes.definitions[base].name == weak_sets::CLASS {
                return Err(self.refuse(node, "WeakSet subclassing is not ported"));
            }
            if self.classes.definitions[base].name == async_context::CLASS {
                return Err(self.refuse(node, "AsyncLocalStorage subclassing is not ported"));
            }
            if self.classes.definitions[base]
                .name
                .starts_with("native_builtin_Text")
            {
                return Err(self.refuse(node, "text codec subclassing is not ported"));
            }
            self.resolve_class(base)?;
        }
        if node.kind() == SyntaxKind::ClassExpression
            || (node.kind() == SyntaxKind::ClassDeclaration
                && node.parent().kind() != SyntaxKind::SourceFile)
        {
            {
                /// A binding declared directly in the module body. Every
                /// function reads and writes its storage, so a class needs no
                /// capture of it.
                fn module_level(declaration: Node) -> bool {
                    let statement = match declaration.kind() {
                        SyntaxKind::VariableDeclaration => declaration.parent().parent(),
                        SyntaxKind::FunctionDeclaration | SyntaxKind::ClassDeclaration => {
                            declaration
                        }
                        _ => return false,
                    };
                    !statement.is_nil()
                        && matches!(
                            statement.kind(),
                            SyntaxKind::VariableStatement
                                | SyntaxKind::FunctionDeclaration
                                | SyntaxKind::ClassDeclaration
                        )
                        && statement.parent().kind() == SyntaxKind::SourceFile
                }
                fn collect(
                    lowerer: &mut Lowerer<'_>,
                    current: Node,
                    class: Node,
                    enclosing_only: bool,
                    captures: &mut Vec<LexicalCapture>,
                ) {
                    // A property name is a descriptor lookup, not a lexical
                    // read. In particular, `this.method()` inside a
                    // constructor arrow must retain `this`; capturing the
                    // method's declaration symbol would invent a nonexistent
                    // local cell for a prototype member.
                    let property_name = parameters::is_property_name(current);
                    let self_reference = current.kind() == SyntaxKind::Identifier
                        && !class.name().is_nil()
                        && lowerer.symbol(current) == lowerer.symbol(class.name());
                    if current.kind() == SyntaxKind::Identifier && !property_name && !self_reference
                    {
                        let symbol = lowerer.symbol(current);
                        if symbol != 0 && !captures.iter().any(|capture| capture.0 == symbol) {
                            let declaration = lowerer.binding_declaration(symbol);
                            if !declaration.is_nil()
                                && !(declaration.pos() >= class.pos()
                                    && declaration.end() <= class.end())
                            {
                                let mut owner = declaration.parent();
                                let mut lexical = false;
                                while !owner.is_nil() && owner.kind() != SyntaxKind::SourceFile {
                                    if matches!(
                                        owner.kind(),
                                        SyntaxKind::FunctionDeclaration
                                            | SyntaxKind::FunctionExpression
                                            | SyntaxKind::ArrowFunction
                                            | SyntaxKind::MethodDeclaration
                                            | SyntaxKind::GetAccessor
                                            | SyntaxKind::SetAccessor
                                    ) {
                                        lexical = true;
                                        break;
                                    }
                                    owner = owner.parent();
                                }
                                lexical |= !enclosing_only
                                    && !module_level(declaration)
                                    && get_source_file_of_node(declaration)
                                        == get_source_file_of_node(class);
                                if lexical {
                                    let ty = if lowerer.required_variable(symbol) {
                                        Type::Dyn
                                    } else {
                                        match lowerer.ty(current) {
                                            // `var Agent = void 0`, which a
                                            // closure assigns later.
                                            Ok(Type::Undefined | Type::Null | Type::Void)
                                            | Err(_) => Type::Dyn,
                                            Ok(ty) => ty,
                                        }
                                    };
                                    captures.push((symbol, current, ty));
                                }
                            }
                        }
                    }
                    current.for_each_child(&mut |child| {
                        collect(lowerer, child, class, enclosing_only, captures);
                        false
                    });
                }
                let mut captures = Vec::new();
                for member in node.members() {
                    // A static member reads the enclosing function's variables
                    // through the class. Module bindings are storage it can
                    // read directly.
                    let is_static = member.modifier_flags().intersects(ModifierFlags::STATIC);
                    if is_static && !static_methods::named_static(member) {
                        continue;
                    }
                    let root = match member.kind() {
                        SyntaxKind::Constructor
                        | SyntaxKind::MethodDeclaration
                        | SyntaxKind::GetAccessor
                        | SyntaxKind::SetAccessor => member.body(),
                        SyntaxKind::PropertyDeclaration => member.initializer(),
                        _ => Node::default(),
                    };
                    // A default value reads the enclosing scope too.
                    if member.kind() != SyntaxKind::PropertyDeclaration && !root.is_nil() {
                        for parameter in member.parameters() {
                            collect(self, parameter, node, is_static, &mut captures);
                        }
                    }
                    if !root.is_nil() {
                        collect(self, root, node, is_static, &mut captures);
                    }
                }
                // A base class's constructor takes its own captures after its
                // parameters (ssh2's KeyExchange subclasses inside one IIFE).
                // The derived class captures those visible here so its super
                // call can pass them; it reads the rest from the base value.
                if let Some(base) = base {
                    let inherited = self.classes.definitions[base].captures.clone();
                    for (symbol, reference, ty) in inherited {
                        if captures.iter().any(|capture| capture.0 == symbol) {
                            continue;
                        }
                        let declaration = self.binding_declaration(symbol);
                        let mut scope = if declaration.is_nil() {
                            Node::NIL
                        } else {
                            declaration.parent()
                        };
                        while !scope.is_nil()
                            && !matches!(
                                scope.kind(),
                                SyntaxKind::Block
                                    | SyntaxKind::SourceFile
                                    | SyntaxKind::CaseBlock
                                    | SyntaxKind::FunctionDeclaration
                                    | SyntaxKind::FunctionExpression
                                    | SyntaxKind::ArrowFunction
                                    | SyntaxKind::MethodDeclaration
                            )
                        {
                            scope = scope.parent();
                        }
                        let mut ancestor = node.parent();
                        while !ancestor.is_nil() && ancestor != scope {
                            ancestor = ancestor.parent();
                        }
                        if scope.is_nil() || ancestor.is_nil() {
                            continue;
                        }
                        captures.push((symbol, reference, ty));
                    }
                }
                self.classes.definitions[index].captures = captures;
            }
        }
        let registry_brand = self.class_registry_brand(node);
        for member in node.members() {
            if member.kind() == SyntaxKind::ClassStaticBlockDeclaration
                && !static_methods::reads_super(member)
                && !static_methods::declares_hoisted_names(member.body())
            {
                continue;
            }
            let static_method = member.modifier_flags().intersects(ModifierFlags::STATIC)
                && member.kind() == SyntaxKind::MethodDeclaration
                && matches!(
                    member.name().kind(),
                    SyntaxKind::Identifier | SyntaxKind::StringLiteral
                )
                && !static_methods::reads_super(member);
            let static_getter = member.modifier_flags().intersects(ModifierFlags::STATIC)
                && member.kind() == SyntaxKind::GetAccessor
                && matches!(
                    member.name().kind(),
                    SyntaxKind::Identifier | SyntaxKind::StringLiteral
                )
                && !static_methods::reads_super(member);
            let static_setter = member.kind() == SyntaxKind::SetAccessor
                && static_methods::named_static(member)
                && !static_methods::reads_super(member);
            let static_field = member.modifier_flags().intersects(ModifierFlags::STATIC)
                && member.kind() == SyntaxKind::PropertyDeclaration
                && matches!(
                    node.kind(),
                    SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                )
                && matches!(
                    member.name().kind(),
                    SyntaxKind::Identifier | SyntaxKind::StringLiteral
                )
                && (!static_methods::reads_super(member)
                    || static_super_initializer(member.initializer()));
            let symbol_method = if matches!(
                member.kind(),
                SyntaxKind::MethodDeclaration
                    | SyntaxKind::PropertyDeclaration
                    | SyntaxKind::GetAccessor
            ) && member.name().kind() == SyntaxKind::ComputedPropertyName
            {
                self.member_symbol_key(member.name())
            } else {
                None
            };
            let static_symbol_method = member.modifier_flags().intersects(ModifierFlags::STATIC)
                && member.kind() == SyntaxKind::MethodDeclaration
                && symbol_method.is_some()
                && !static_methods::reads_super(member);
            let registry_brand_member = registry_brand
                .as_ref()
                .is_some_and(|(_, method, getter)| member == *method || member == *getter);
            if member.kind() == SyntaxKind::PropertyDeclaration
                && member.name().kind() == SyntaxKind::ComputedPropertyName
            {
                let key = member.name().expression();
                let symbol = self.checker.get_symbol_at_location(key, false).0;
                let declaration = (symbol != 0)
                    .then(|| {
                        self.checker
                            .sym(source_frontend::prelude::SymbolId(symbol))
                            .declarations
                            .iter()
                            .copied()
                            .find(|declaration| {
                                !declaration.is_nil()
                                    && matches!(
                                        declaration.kind(),
                                        SyntaxKind::VariableDeclaration
                                            | SyntaxKind::BindingElement
                                    )
                            })
                    })
                    .flatten();
                // `[Symbol.asyncIterator];` (jose's JWKSMultipleMatchingKeys):
                // a well-known symbol is a stable key without a local const.
                let well_known = key.kind() == SyntaxKind::PropertyAccessExpression
                    && key.expression().kind() == SyntaxKind::Identifier
                    && key.expression().text() == "Symbol"
                    && symbol_method.is_some();
                if !well_known
                    && (key.kind() != SyntaxKind::Identifier
                        || symbol_method.is_none()
                        || !declaration.is_some_and(|declaration| {
                            matches!(
                                declaration.kind(),
                                SyntaxKind::VariableDeclaration | SyntaxKind::BindingElement
                            ) && declaration.end() <= node.pos()
                                && get_source_file_of_node(declaration)
                                    == get_source_file_of_node(node)
                        }))
                {
                    return Err(self.refuse(
                        member,
                        "computed class field needs an earlier local const symbol",
                    ));
                }
            }
            if (member.modifier_flags().intersects(ModifierFlags::STATIC)
                && !static_method
                && !static_getter
                && !static_setter
                && !static_field
                && !static_symbol_method
                && !registry_brand_member)
                || member
                    .modifiers()
                    .nodes()
                    .into_iter()
                    .any(|m| m.kind() == SyntaxKind::Decorator)
                || (member.kind() != SyntaxKind::Constructor
                    && (!matches!(
                        member.kind(),
                        SyntaxKind::PropertyDeclaration
                            | SyntaxKind::MethodDeclaration
                            | SyntaxKind::GetAccessor
                            | SyntaxKind::SetAccessor
                    ) || !matches!(
                        member.name().kind(),
                        SyntaxKind::Identifier | SyntaxKind::StringLiteral
                    ) && !(matches!(
                        member.kind(),
                        SyntaxKind::PropertyDeclaration
                            | SyntaxKind::MethodDeclaration
                            | SyntaxKind::GetAccessor
                    ) && member.name().kind() == SyntaxKind::PrivateIdentifier)
                        && symbol_method.is_none()
                        && !registry_brand_member))
            {
                return Err(self.refuse(
                    member,
                    "class static/computed members, private accessors and decorators are not ported",
                ));
            }
            if let Some(key) = symbol_method.filter(|_| {
                matches!(
                    member.kind(),
                    SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
                ) && !member.modifier_flags().intersects(ModifierFlags::STATIC)
            }) {
                self.classes.symbol_nodes.insert((index, key), member);
            }
        }
        self.classes.definitions[index].base = base;
        self.inventory_private_slots(index)?;
        for member in node.members().into_iter().filter(|m| {
            matches!(
                m.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
            ) && !m.modifier_flags().intersects(ModifierFlags::STATIC)
                && !matches!(
                    m.name().kind(),
                    SyntaxKind::ComputedPropertyName | SyntaxKind::PrivateIdentifier
                )
        }) {
            let name = member.name().text();
            if ir::reserved_method_name(name)
                || (name == "valueOf" && self.classes.subclass(&definition.name, "%Error"))
            {
                return Err(self.refuse(
                    member,
                    "reserved methods and Error coercion overrides are not ported",
                ));
            }
        }
        // The initial descriptor model separates prototype accessors from data
        // slots and methods. Do not silently merge incompatible declarations.
        for member in node.members().into_iter().filter(|m| {
            matches!(
                m.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::PropertyDeclaration
            ) && !m.modifier_flags().intersects(ModifierFlags::STATIC)
                && !matches!(
                    m.name().kind(),
                    SyntaxKind::ComputedPropertyName | SyntaxKind::PrivateIdentifier
                )
        }) {
            if let Some(base) = base
                && self.classes.accessor(base, member.name().text()).is_some()
            {
                return Err(self.refuse(
                    member,
                    "accessor/data or accessor/method shadowing is not ported",
                ));
            }
        }
        for member in node.members().into_iter().filter(|m| {
            matches!(m.kind(), SyntaxKind::GetAccessor | SyntaxKind::SetAccessor)
                && !m.modifier_flags().intersects(ModifierFlags::STATIC)
        }) {
            let name = member.name().text();
            let mut owner = Some(index);
            while let Some(current) = owner {
                if self.classes.definitions[current].node.is_nil() {
                    break;
                }
                if self.classes.definitions[current]
                    .node
                    .members()
                    .into_iter()
                    .any(|m| {
                        matches!(
                            m.kind(),
                            SyntaxKind::MethodDeclaration | SyntaxKind::PropertyDeclaration
                        ) && !m.modifier_flags().intersects(ModifierFlags::STATIC)
                            && !m.modifier_flags().intersects(ModifierFlags::ABSTRACT)
                            && !matches!(
                                m.name().kind(),
                                SyntaxKind::ComputedPropertyName | SyntaxKind::PrivateIdentifier
                            )
                            && m.name().text() == name
                    })
                {
                    return Err(self.refuse(
                        member,
                        "accessor/data or accessor/method shadowing is not ported",
                    ));
                }
                owner = self.classes.definitions[current].base;
            }
        }
        self.classes.definitions[index].resolved = true;
        self.classes.definitions[index].resolving = false;
        Ok(())
    }

    pub(super) fn class_declaration(&mut self, node: Node) -> Result<Vec<Stmt>, String> {
        if self.return_type.is_some() || node.parent().kind() != SyntaxKind::SourceFile {
            if node.name().is_nil() || node.name().kind() != SyntaxKind::Identifier {
                return Err(self.refuse(node, "local class declaration requires a name"));
            }
            let value = self.class_expression(node)?;
            let symbol = self.symbol(node.name());
            if self.recursive_functions.contains_key(&symbol)
                && let Some(local) = self.bindings.get(&symbol).cloned()
                && local.r#type == Type::Dyn
                && local.boxed
            {
                let value = self.coerce(value, Type::Dyn, node)?;
                return Ok(vec![Stmt::Assign {
                    local_id: local.id,
                    value: Expr::LibCall {
                        r#fn: "lexical.initialize".into(),
                        args: vec![value],
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    },
                    initializes_global: false,
                    loc: self.loc(node),
                }]);
            }
            let local = Local {
                id: format!("v{}", self.locals.len()),
                name: node.name().text().into(),
                r#type: value.ty(),
                mutable: true,
                boxed: false,
            };
            self.locals.push(local.clone());
            self.bindings.insert(symbol, local.clone());
            return Ok(vec![Stmt::VarDecl {
                local_id: local.id,
                init: value,
                loc: self.loc(node),
            }]);
        }
        let index = self
            .class_symbol(node.name())
            .ok_or_else(|| self.refuse(node, "class has no native identity"))?;
        self.resolve_class(index)?;
        let mut body = Vec::new();
        if let Some(base) = self.host_prototype_base(node) {
            let class = self.class_ref(index, node, None)?;
            body.push(self.link_host_base(node, base, class)?);
        } else if let Some(heritage) = self.function_heritage(index) {
            let class = self.class_ref(index, node, None)?;
            body.push(self.extend_function(node, heritage, class)?);
        } else if let Some(value) = self.class_heritage_value(node)? {
            let class = self.class_ref(index, node, None)?;
            body.push(Stmt::Expression {
                expr: Expr::LibCall {
                    r#fn: "class.setParent".into(),
                    args: vec![class, value],
                    r#type: Type::Void,
                    loc: self.loc(node),
                },
                loc: self.loc(node),
            });
        }
        body.extend(self.class_computed_symbol_keys(node, None)?);
        body.extend(self.initialize_private_storage(index, node)?);
        body.extend(self.exported_static_methods(index, node)?);
        body.extend(self.initialize_static_fields(index, node, None)?);
        let token = self.classes.definitions[index].token.as_ref().unwrap();
        body.push(Stmt::Assign {
            local_id: token.id.clone(),
            initializes_global: true,
            value: Expr::NumLit {
                value: 1.0,
                spelling: None,
                r#type: Type::F64,
                loc: self.loc(node),
            },
            loc: self.loc(node),
        });
        Ok(body)
    }

    /// Computed names are read at class definition, even for unused methods.
    /// The binding read retains module initialization and TDZ semantics.
    fn class_computed_symbol_keys(
        &mut self,
        node: Node,
        receiver: Option<Expr>,
    ) -> Result<Vec<Stmt>, String> {
        let mut body = Vec::new();
        let index = if node.kind() == SyntaxKind::ClassExpression {
            self.classes.definitions.iter().position(|definition| {
                definition.node == node
                    || (definition.file == self.file
                        && definition.node.pos() == node.pos()
                        && definition.node.end() == node.end())
            })
        } else {
            self.class_symbol(node.name())
        }
        .ok_or_else(|| self.refuse(node, "class has no native identity"))?;
        let mut definitions = HashMap::new();
        for member in node.members() {
            if matches!(
                member.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
            ) && member.name().kind() == SyntaxKind::ComputedPropertyName
                && let Some(key) = self.member_symbol_key(member.name())
                && let Some(previous) = definitions.insert(
                    (
                        key,
                        member.modifier_flags().intersects(ModifierFlags::STATIC),
                    ),
                    member,
                )
                && !(parameter_abi::is_javascript(node)
                    && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                    && previous.kind() == SyntaxKind::MethodDeclaration
                    && member.kind() == SyntaxKind::MethodDeclaration)
            {
                return Err(self.refuse(member, "overloaded symbol method bodies are not ported"));
            }
        }
        for member in node.members() {
            if !matches!(
                member.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
            ) || member.name().kind() != SyntaxKind::ComputedPropertyName
            {
                continue;
            }
            let key = member.name().expression();
            if let Some(symbol_key) = self.member_symbol_key(member.name()) {
                let value = self.expression(key)?;
                let value = self.coerce(value, Type::Symbol, key)?;
                if member.modifier_flags().intersects(ModifierFlags::STATIC) {
                    if member.kind() != SyntaxKind::MethodDeclaration {
                        return Err(self.refuse(member, "static symbol accessors are not ported"));
                    }
                    let callable = self.static_symbol_method_value(index, symbol_key, member)?;
                    let class = if let Some(receiver) = &receiver {
                        receiver.clone()
                    } else {
                        self.class_ref(index, node, None)?
                    };
                    body.push(Stmt::Expression {
                        expr: Expr::LibCall {
                            r#fn: "class.staticSymbolDefine".into(),
                            args: vec![class, value, callable],
                            r#type: Type::Void,
                            loc: self.loc(member),
                        },
                        loc: self.loc(key),
                    });
                    continue;
                }
                // JavaScript permits repeated methods. Evaluate every key in
                // order, but only the last body owns the prototype slot.
                let descriptor = if definitions.get(&(symbol_key, false)) == Some(&member)
                    && member.type_parameters().is_empty()
                    && !member.body().is_nil()
                {
                    Some(self.request_symbol_method(index, symbol_key, member)?)
                } else {
                    None
                };
                let expr = if let Some(descriptor) = descriptor {
                    let class = if let Some(receiver) = &receiver {
                        receiver.clone()
                    } else {
                        self.class_ref(index, node, None)?
                    };
                    Expr::LibCall {
                        r#fn: format!("class.symbolDefine:{}", descriptor.name),
                        args: vec![class, value],
                        r#type: Type::Void,
                        loc: self.loc(member),
                    }
                } else {
                    value
                };
                body.push(Stmt::Expression {
                    expr,
                    loc: self.loc(key),
                });
            }
        }
        Ok(body)
    }

    pub(super) fn initialize_static_fields(
        &mut self,
        index: usize,
        node: Node,
        receiver: Option<Expr>,
    ) -> Result<Vec<Stmt>, String> {
        let fields = node
            .members()
            .into_iter()
            .filter(|member| {
                member.kind() == SyntaxKind::ClassStaticBlockDeclaration
                    || (member.kind() == SyntaxKind::PropertyDeclaration
                        && member.modifier_flags().intersects(ModifierFlags::STATIC)
                        && !member.modifier_flags().intersects(ModifierFlags::AMBIENT))
            })
            .collect::<Vec<_>>();
        if fields.is_empty() {
            return Ok(Vec::new());
        }
        self.layout_class(index)?;
        // Static storage operations materialize the class value in IR, whose
        // contract requires its constructor to be present even if the source
        // never reads the declaration's outer binding.
        self.request_constructor(index)?;
        let class_name = self.classes.definitions[index].name.clone();
        let mut body = Vec::new();
        for field in fields {
            let class = receiver.clone().unwrap_or_else(|| Expr::ClassRef {
                class_name: class_name.clone(),
                r#type: Type::Classval {
                    class_name: class_name.clone(),
                },
                loc: self.loc(field),
            });
            if field.kind() == SyntaxKind::ClassStaticBlockDeclaration {
                // Evaluate effects in source order with the actual class value
                // as this, including for class expressions created in a factory.
                let local = self.construction_local(class.ty(), false);
                body.push(Stmt::VarDecl {
                    local_id: local.id.clone(),
                    init: class,
                    loc: self.loc(field),
                });
                let previous = self.instance_this.replace(local);
                let statements = self.statements(field.body().statements());
                self.instance_this = previous;
                body.extend(statements?);
                continue;
            }
            self.function_data_key(field, field.name().text())?;
            let mut current = Some(index);
            while let Some(owner) = current {
                let definition = &self.classes.definitions[owner];
                if !definition.node.is_nil()
                    && definition.node.members().into_iter().any(|member| {
                        member.kind() == SyntaxKind::MethodDeclaration
                            && member.modifier_flags().intersects(ModifierFlags::STATIC)
                            && member.name().text() == field.name().text()
                    })
                {
                    return Err(self.refuse(
                        field,
                        "static field and method shadowing requires shared class descriptors",
                    ));
                }
                current = definition.base;
            }
            let init = field.initializer();
            let value = if init.is_nil() {
                self.coerce(
                    Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: self.loc(field),
                    },
                    Type::Dyn,
                    field,
                )?
            } else {
                self.expected_expression(init, Type::Dyn)?
            };
            // The value is confined to a data-slot operation; class erasure
            // remains fenced when methods cannot be represented dynamically.
            let obj = Expr::DynFrom {
                value: Box::new(class),
                r#type: Type::Dyn,
                loc: self.loc(field),
            };
            let key = Expr::StrLit {
                value: field.name().text().into(),
                r#type: Type::String,
                loc: self.loc(field),
            };
            body.push(self.checked_dynamic_property_set(field, obj, key, value)?);
        }
        Ok(body)
    }

    pub(super) fn class_data_receiver(
        &mut self,
        value: Expr,
        name: &str,
        site: Node,
    ) -> Result<Expr, String> {
        if let Type::Classval { class_name } = value.ty()
            && self.classes.has_static_methods(&class_name)
        {
            let mut current = self
                .classes
                .definitions
                .iter()
                .position(|definition| definition.name == class_name);
            let mut static_data = false;
            let mut static_method = false;
            while let Some(index) = current {
                let definition = &self.classes.definitions[index];
                static_data |= !definition.node.is_nil()
                    && definition.node.members().into_iter().any(|member| {
                        member.kind() == SyntaxKind::PropertyDeclaration
                            && member.modifier_flags().intersects(ModifierFlags::STATIC)
                            && matches!(
                                member.name().kind(),
                                SyntaxKind::Identifier | SyntaxKind::StringLiteral
                            )
                            && member.name().text() == name
                    });
                static_method |= !definition.node.is_nil()
                    && definition.node.members().into_iter().any(|member| {
                        member.kind() == SyntaxKind::MethodDeclaration
                            && member.modifier_flags().intersects(ModifierFlags::STATIC)
                            && member.name().text() == name
                    });
                current = definition.base;
            }
            if static_data {
                return Ok(Expr::DynFrom {
                    value: Box::new(value),
                    r#type: Type::Dyn,
                    loc: self.loc(site),
                });
            }
            let member = if site.kind() == SyntaxKind::BinaryExpression {
                site.left()
            } else {
                site
            };
            let ty = self.ty(member)?;
            if static_method
                && self
                    .native_type_contains(&ty, |part| matches!(part, Type::Dyn | Type::Func { .. }))
            {
                return Err(self.refuse(
                    site,
                    "callable or unknown static fields need shared class descriptors",
                ));
            }
            return Ok(Expr::DynFrom {
                value: Box::new(value),
                r#type: Type::Dyn,
                loc: self.loc(site),
            });
        }
        self.coerce(value, Type::Dyn, site)
    }

    pub(super) fn static_forward_read(&mut self, node: Node) -> bool {
        let index = if node.expression().kind() == SyntaxKind::ThisKeyword {
            let mut ancestor = node.parent();
            while !ancestor.is_nil()
                && ancestor.kind() != SyntaxKind::SourceFile
                && ancestor.kind() != SyntaxKind::PropertyDeclaration
            {
                ancestor = ancestor.parent();
            }
            if ancestor.is_nil() || ancestor.kind() != SyntaxKind::PropertyDeclaration {
                return false;
            }
            let Some(index) = self
                .classes
                .definitions
                .iter()
                .position(|definition| definition.node == ancestor.parent())
            else {
                return false;
            };
            index
        } else {
            let Some(index) = self.class_symbol(node.expression()) else {
                return false;
            };
            index
        };
        let class = self.classes.definitions[index].node;
        let mut field = node.parent();
        while !field.is_nil() && field.kind() != SyntaxKind::SourceFile {
            if field.kind() == SyntaxKind::PropertyDeclaration
                && field.modifier_flags().intersects(ModifierFlags::STATIC)
                && field.parent() == class
            {
                let declarations = class
                    .members()
                    .into_iter()
                    .filter(|member| {
                        member.kind() == SyntaxKind::PropertyDeclaration
                            && member.modifier_flags().intersects(ModifierFlags::STATIC)
                            && !member.modifier_flags().intersects(ModifierFlags::AMBIENT)
                            && member.name().text() == node.name().text()
                    })
                    .collect::<Vec<_>>();
                return declarations
                    .iter()
                    .any(|member| member.pos() >= field.pos())
                    && !declarations.iter().any(|member| member.pos() < field.pos());
            }
            field = field.parent();
        }
        false
    }

    pub(super) fn static_super_receiver(&mut self, member: Node) -> Result<Expr, String> {
        let parent = member.parent();
        let field =
            if parent.kind() == SyntaxKind::BinaryExpression && static_super_initializer(parent) {
                parent.parent()
            } else {
                parent
            };
        if field.kind() != SyntaxKind::PropertyDeclaration
            || !field.modifier_flags().intersects(ModifierFlags::STATIC)
            || (field.initializer() != member && field.initializer() != parent)
        {
            return Err(self.refuse(
                member,
                "static super access requires a direct field initializer",
            ));
        }
        let index = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.node == field.parent())
            .ok_or_else(|| self.refuse(member, "static super receiver has no class identity"))?;
        let base = self.classes.definitions[index].base.ok_or_else(|| {
            self.refuse(
                member,
                "static super properties require a represented base class",
            )
        })?;
        let mut current = Some(base);
        let mut represented = false;
        while let Some(owner) = current {
            let definition = &self.classes.definitions[owner];
            if !definition.node.is_nil()
                && definition.node.members().into_iter().any(|candidate| {
                    candidate.kind() == SyntaxKind::PropertyDeclaration
                        && candidate.modifier_flags().intersects(ModifierFlags::STATIC)
                        && !candidate
                            .modifier_flags()
                            .intersects(ModifierFlags::AMBIENT)
                        && candidate.name().text() == member.name().text()
                })
            {
                represented = true;
                break;
            }
            current = definition.base;
        }
        if !represented {
            return Err(self.refuse(
                member,
                "static super property needs a represented base data field",
            ));
        }
        self.request_constructor(base)?;
        let name = self.classes.definitions[base].name.clone();
        Ok(Expr::ClassRef {
            class_name: name.clone(),
            r#type: Type::Classval { class_name: name },
            loc: self.loc(member.expression()),
        })
    }

    fn layout_class(&mut self, index: usize) -> Result<(), String> {
        if self.classes.layouts[index].is_some() {
            return Ok(());
        }
        let root = self.classes.layout_active.is_empty();
        self.classes.layout_active.insert(index);
        let saved_file =
            std::mem::replace(&mut self.file, self.classes.definitions[index].file.clone());
        let mut result = self.layout_class_inner(index);
        self.file = saved_file;
        self.classes.layout_active.remove(&index);
        if result.is_ok() && root {
            while let Some(deferred) = self.classes.layout_deferred.pop_front() {
                if deferred != index
                    && self.classes.layouts[deferred].is_none()
                    && let Err(error) = self.layout_class(deferred)
                {
                    result = Err(error);
                    break;
                }
            }
        }
        if result.is_err() {
            self.classes.layouts[index] = None;
        }
        result
    }

    /// Whether an instance member of a base class names `this.name`.
    fn base_class_refers_to(&self, mut base: Option<usize>, name: &str) -> bool {
        fn refers(node: Node, name: &str) -> bool {
            if node.kind() == SyntaxKind::PropertyAccessExpression
                && node.expression().kind() == SyntaxKind::ThisKeyword
                && node.name().kind() == SyntaxKind::Identifier
                && node.name().text() == name
            {
                return true;
            }
            let mut found = false;
            node.for_each_child(&mut |child| {
                found |= refers(child, name);
                found
            });
            found
        }
        let mut seen = HashSet::new();
        while let Some(index) = base {
            let definition = &self.classes.definitions[index];
            if !seen.insert(index) || definition.node.is_nil() {
                return false;
            }
            if definition.node.members().into_iter().any(|member| {
                !member.modifier_flags().intersects(ModifierFlags::STATIC) && refers(member, name)
            }) {
                return true;
            }
            base = definition.base;
        }
        false
    }

    fn layout_class_inner(&mut self, index: usize) -> Result<(), String> {
        self.resolve_class(index)?;
        let definition = self.classes.definitions[index].clone();
        if let Some(base) = definition.base {
            self.layout_class(base)?;
        }
        let error = self.classes.subclass(&definition.name, "%Error");
        let mut layout = ir::Class {
            name: definition.name.clone(),
            js_name: function_properties::js_function_name(definition.node).unwrap_or_default(),
            runtime: false,
            base: definition
                .base
                .map(|base| self.classes.definitions[base].name.clone()),
            captures: definition
                .captures
                .iter()
                .map(|capture| capture.2.clone())
                .collect(),
            methods: vec![],
            symbol_methods: vec![],
            symbol_brand: self
                .class_registry_brand(definition.node)
                .map(|(key, _, _)| key),
            static_names: vec![],
            method_names: vec![],
            fields: definition
                .base
                .map(|base| self.classes.layouts[base].as_ref().unwrap().fields.clone())
                .unwrap_or_default(),
            loc: Loc {
                file: definition.file.clone(),
                start: definition.node.pos().max(0),
                end: definition.node.end(),
            },
        };
        let mut sources = definition
            .node
            .members()
            .into_iter()
            .filter(|n| {
                n.kind() == SyntaxKind::PropertyDeclaration
                    && !matches!(
                        n.name().kind(),
                        SyntaxKind::PrivateIdentifier | SyntaxKind::ComputedPropertyName
                    )
                    && !n.modifier_flags().intersects(ModifierFlags::STATIC)
            })
            .map(|n| (n.name().text().to_string(), n))
            .collect::<Vec<_>>();
        // JavaScript fields can be introduced by assignments in constructors
        // or instance methods. Allocate their slots up front without moving
        // the writes so later property reads do not depend on lowering order.
        fn assigned(node: Node, fields: &mut Vec<(String, Node)>) {
            if node.is_nil() {
                return;
            }
            if matches!(
                node.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ClassDeclaration
                    | SyntaxKind::ClassExpression
            ) {
                return;
            }
            if node.kind() == SyntaxKind::BinaryExpression
                && node.operator_token().kind() == SyntaxKind::EqualsToken
            {
                let left = node.left();
                if left.kind() == SyntaxKind::PropertyAccessExpression
                    && left.expression().kind() == SyntaxKind::ThisKeyword
                    && left.name().kind() != SyntaxKind::PrivateIdentifier
                {
                    let name = left.name().text().to_string();
                    if name != "__proto__" && !fields.iter().any(|(n, _)| *n == name) {
                        fields.push((name, left));
                    }
                }
            }
            node.for_each_child(&mut |child| {
                assigned(child, fields);
                false
            });
        }
        for ctor in definition
            .node
            .members()
            .into_iter()
            .filter(|n| n.kind() == SyntaxKind::Constructor)
        {
            for param in ctor
                .parameters()
                .into_iter()
                .filter(|param| parameter_property(*param))
            {
                if param.name().kind() != SyntaxKind::Identifier {
                    return Err(self.refuse(
                        param,
                        "constructor binding-pattern properties are not ported",
                    ));
                }
                let name = param.name().text().to_string();
                if self.classes.accessor(index, &name).is_some() {
                    return Err(
                        self.refuse(param, "parameter property/accessor shadowing is not ported")
                    );
                }
                if !sources.iter().any(|(field, _)| *field == name) {
                    sources.push((name, param));
                }
            }
            assigned(ctor.body(), &mut sources);
        }
        for member in definition.node.members().into_iter().filter(|member| {
            !member.modifier_flags().intersects(ModifierFlags::STATIC)
                && matches!(
                    member.kind(),
                    SyntaxKind::MethodDeclaration
                        | SyntaxKind::GetAccessor
                        | SyntaxKind::SetAccessor
                )
        }) {
            assigned(member.body(), &mut sources);
        }
        let abstract_fields = definition
            .node
            .members()
            .into_iter()
            .filter(|member| {
                member.kind() == SyntaxKind::PropertyDeclaration
                    && member.modifier_flags().intersects(ModifierFlags::ABSTRACT)
                    && matches!(
                        member.name().kind(),
                        SyntaxKind::Identifier | SyntaxKind::StringLiteral
                    )
            })
            .map(|member| member.name().text().to_string())
            .collect::<HashSet<_>>();
        sources.retain(|(name, _)| !abstract_fields.contains(name));
        let contract = self.class_contract(definition.node).cloned();
        sources.retain(|(name, node)| {
            node.kind() == SyntaxKind::PropertyDeclaration
                || self.classes.accessor(index, name).is_none()
                    && !self.classes.stream_accessor(&layout.name, name)
        });
        for (name, field) in sources {
            if name.starts_with('%') || name == "__proto__" {
                return Err(self.refuse(field, "reserved class field names are not ported"));
            }
            let assignment = field.parent();
            let dynamic_parameter_assignment = if field.kind() == SyntaxKind::PropertyDeclaration {
                fn assigned_dynamic_parameter(
                    lowerer: &mut Lowerer<'_>,
                    node: Node,
                    name: &str,
                ) -> bool {
                    if node.is_nil()
                        || matches!(
                            node.kind(),
                            SyntaxKind::FunctionDeclaration
                                | SyntaxKind::FunctionExpression
                                | SyntaxKind::ArrowFunction
                                | SyntaxKind::ClassDeclaration
                                | SyntaxKind::ClassExpression
                        )
                    {
                        return false;
                    }
                    if node.kind() == SyntaxKind::BinaryExpression
                        && node.operator_token().kind() == SyntaxKind::EqualsToken
                    {
                        let left = node.left();
                        let right = receivers::reference_node(node.right());
                        let source_symbol = if right.kind() == SyntaxKind::Identifier {
                            lowerer.symbol(right)
                        } else {
                            0
                        };
                        if left.kind() == SyntaxKind::PropertyAccessExpression
                            && left.expression().kind() == SyntaxKind::ThisKeyword
                            && left.name().text() == name
                            && source_symbol != 0
                            && lowerer.data_bindings.contains(&source_symbol)
                        {
                            return true;
                        }
                        // `this.cache = new LRUCache()` into a field declared
                        // with a structural interface: keep the class
                        // instance (identity, getters, methods) as its owning
                        // value instead of copying it into a record view.
                        if left.kind() == SyntaxKind::PropertyAccessExpression
                            && left.expression().kind() == SyntaxKind::ThisKeyword
                            && left.name().text() == name
                            && right.kind() == SyntaxKind::NewExpression
                            && lowerer.class_symbol(right.expression()).is_some()
                        {
                            let declared = lowerer.checker.get_type_at_location(left);
                            let structural = match lowerer.type_id(declared) {
                                Some(Type::Record { .. }) => true,
                                Some(Type::Union { union_id }) => lowerer.unions[union_id]
                                    .arms
                                    .iter()
                                    .any(|arm| matches!(arm, Type::Record { .. })),
                                _ => false,
                            };
                            if structural {
                                return true;
                            }
                        }
                    }
                    let mut found = false;
                    node.for_each_child(&mut |child| {
                        found |= assigned_dynamic_parameter(lowerer, child, name);
                        found
                    });
                    found
                }
                // `this.field = new Class()` into an interface-typed field can
                // happen in any instance member (lazy getters included).
                fn assigned_class_instance(
                    lowerer: &mut Lowerer<'_>,
                    node: Node,
                    name: &str,
                ) -> bool {
                    if node.is_nil()
                        || matches!(
                            node.kind(),
                            SyntaxKind::FunctionDeclaration
                                | SyntaxKind::FunctionExpression
                                | SyntaxKind::ClassDeclaration
                                | SyntaxKind::ClassExpression
                        )
                    {
                        return false;
                    }
                    if node.kind() == SyntaxKind::BinaryExpression
                        && node.operator_token().kind() == SyntaxKind::EqualsToken
                    {
                        let left = node.left();
                        let right = receivers::reference_node(node.right());
                        if left.kind() == SyntaxKind::PropertyAccessExpression
                            && left.expression().kind() == SyntaxKind::ThisKeyword
                            && left.name().text() == name
                            && right.kind() == SyntaxKind::NewExpression
                            && lowerer.class_symbol(right.expression()).is_some()
                        {
                            let declared = lowerer.checker.get_type_at_location(left);
                            let structural = match lowerer.type_id(declared) {
                                Some(Type::Record { .. }) => true,
                                Some(Type::Union { union_id }) => lowerer.unions[union_id]
                                    .arms
                                    .iter()
                                    .any(|arm| matches!(arm, Type::Record { .. })),
                                _ => false,
                            };
                            if structural {
                                return true;
                            }
                        }
                    }
                    let mut found = false;
                    node.for_each_child(&mut |child| {
                        found |= assigned_class_instance(lowerer, child, name);
                        found
                    });
                    found
                }
                definition
                    .node
                    .members()
                    .into_iter()
                    .filter(|member| member.kind() == SyntaxKind::Constructor)
                    .any(|constructor| assigned_dynamic_parameter(self, constructor.body(), &name))
                    || definition.node.members().into_iter().any(|member| {
                        matches!(
                            member.kind(),
                            SyntaxKind::MethodDeclaration
                                | SyntaxKind::GetAccessor
                                | SyntaxKind::SetAccessor
                        ) && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                            && assigned_class_instance(self, member.body(), &name)
                    })
            } else {
                false
            };
            let planned_assignment = if parameter_abi::is_javascript(definition.node)
                && field.kind() == SyntaxKind::PropertyDeclaration
                && field.initializer().is_nil()
            {
                let mut assigned_from = None;
                let mut compatible = true;
                for constructor in definition
                    .node
                    .members()
                    .into_iter()
                    .filter(|member| member.kind() == SyntaxKind::Constructor)
                {
                    for statement in constructor.body().statements() {
                        if statement.kind() != SyntaxKind::ExpressionStatement {
                            continue;
                        }
                        let assignment = statement.expression();
                        if assignment.kind() != SyntaxKind::BinaryExpression
                            || assignment.operator_token().kind() != SyntaxKind::EqualsToken
                        {
                            continue;
                        }
                        let left = assignment.left();
                        let right = assignment.right();
                        if left.kind() == SyntaxKind::PropertyAccessExpression
                            && left.expression().kind() == SyntaxKind::ThisKeyword
                            && left.name().text() == name
                        {
                            let Some(candidate) = self.planned_argument_type(right) else {
                                compatible = false;
                                break;
                            };
                            if assigned_from
                                .as_ref()
                                .is_some_and(|current| *current != candidate)
                            {
                                compatible = false;
                                break;
                            }
                            assigned_from = Some(candidate);
                        }
                    }
                    if !compatible {
                        break;
                    }
                }
                compatible.then_some(assigned_from).flatten()
            } else if parameter_abi::is_javascript(definition.node)
                && field.kind() == SyntaxKind::PropertyDeclaration
                && matches!(
                    field.initializer().kind(),
                    SyntaxKind::NullKeyword | SyntaxKind::Identifier
                )
                && (field.initializer().kind() == SyntaxKind::NullKeyword
                    || (field.initializer().text() == "undefined"
                        && self.symbol(field.initializer()) == 0))
            {
                fn writes(node: Node, name: &str, values: &mut Vec<Node>) {
                    if matches!(
                        node.kind(),
                        SyntaxKind::FunctionDeclaration
                            | SyntaxKind::FunctionExpression
                            | SyntaxKind::ClassDeclaration
                            | SyntaxKind::ClassExpression
                    ) {
                        return;
                    }
                    if node.kind() == SyntaxKind::BinaryExpression
                        && node.operator_token().kind() == SyntaxKind::EqualsToken
                    {
                        let left = node.left();
                        if left.kind() == SyntaxKind::PropertyAccessExpression
                            && left.expression().kind() == SyntaxKind::ThisKeyword
                            && left.name().text() == name
                        {
                            values.push(node.right());
                        }
                    }
                    node.for_each_child(&mut |child| {
                        writes(child, name, values);
                        false
                    });
                }
                let mut writes_to_field = Vec::new();
                for member in definition.node.members() {
                    if matches!(
                        member.kind(),
                        SyntaxKind::Constructor
                            | SyntaxKind::MethodDeclaration
                            | SyntaxKind::GetAccessor
                            | SyntaxKind::SetAccessor
                    ) && !member.body().is_nil()
                    {
                        writes(member.body(), &name, &mut writes_to_field);
                    }
                }
                let mut arms = vec![if field.initializer().kind() == SyntaxKind::NullKeyword {
                    Type::Null
                } else {
                    Type::Undefined
                }];
                let mut compatible = !writes_to_field.is_empty();
                for value in writes_to_field {
                    let candidate = self
                        .planned_argument_type(value)
                        .or_else(|| self.ty(value).ok());
                    let Some(candidate) = candidate else {
                        compatible = false;
                        break;
                    };
                    match candidate {
                        Type::Union { union_id } => arms.extend(self.unions[union_id].arms.clone()),
                        candidate => arms.push(candidate),
                    }
                }
                compatible.then(|| self.intern_union(arms)).flatten()
            } else if parameter_abi::is_javascript(definition.node)
                && field.kind() == SyntaxKind::PropertyAccessExpression
                && assignment.kind() == SyntaxKind::BinaryExpression
                && assignment.operator_token().kind() == SyntaxKind::EqualsToken
            {
                let right = assignment.right();
                if right.kind() == SyntaxKind::Identifier {
                    let symbol = self.symbol(right);
                    self.js_parameter_types.get(&symbol).cloned()
                } else if right.kind() == SyntaxKind::CallExpression
                    && right.expression().kind() == SyntaxKind::PropertyAccessExpression
                    && right.expression().name().text() == "map"
                    && right.expression().expression().kind()
                        == SyntaxKind::PropertyAccessExpression
                    && right.expression().expression().expression().kind()
                        == SyntaxKind::ThisKeyword
                    && layout.fields.iter().any(|slot| {
                        slot.name == right.expression().expression().name().text()
                            && match &slot.r#type {
                                Type::Array { .. } => true,
                                Type::Union { union_id } => self.unions[*union_id]
                                    .arms
                                    .iter()
                                    .any(|arm| matches!(arm, Type::Array { .. })),
                                _ => false,
                            }
                    })
                {
                    let callback = right.arguments().get(0);
                    let body = callback.body();
                    let result = if body.kind() == SyntaxKind::Block {
                        body.statements()
                            .into_iter()
                            .find(|statement| statement.kind() == SyntaxKind::ReturnStatement)
                            .map(|statement| statement.expression())
                    } else if !body.is_nil() {
                        Some(body)
                    } else {
                        None
                    };
                    result
                        .and_then(|result| self.ty(result).ok())
                        .map(|elem| Type::Array {
                            elem: Box::new(elem),
                        })
                } else {
                    None
                }
            } else {
                None
            };
            let ty = if dynamic_parameter_assignment {
                // The constructor parameter owns a class instance forwarded
                // through a structural interface. Store that same NativeValue
                // in the field; a record slot would copy or reject the class.
                Type::Dyn
            } else if error && matches!(name.as_str(), "name" | "message") {
                Type::Dyn
            } else if let Some(ty) = planned_assignment
                .as_ref()
                .filter(|ty| **ty != Type::Dyn)
                .cloned()
            {
                // Closed-world constructor calls can give an otherwise-`any`
                // JavaScript parameter a stable ABI. A direct `this.x = p`
                // assignment owns that same layout; retaining the checker's
                // erased field would discard array/container operations in
                // every method that subsequently reads `this.x`.
                ty
            } else if let Some((_, ty)) = contract
                .as_ref()
                // A private field (`private providers: Map<...> = new Map()`
                // in Recker's AI client) is not part of the published class
                // surface: its own declared type owns the layout.
                .filter(|_| {
                    !(field.kind() == SyntaxKind::PropertyDeclaration
                        && (field.modifier_flags().intersects(ModifierFlags::PRIVATE)
                            || field.name().kind() == SyntaxKind::PrivateIdentifier))
                })
                .and_then(|c| c.fields.iter().find(|(n, _)| *n == name))
            {
                ty.clone().ok_or_else(|| {
                    self.refuse(field, "public class field has no native representation")
                })?
            } else if let Some(ty) = planned_assignment {
                ty
            } else if field.kind() == SyntaxKind::PropertyAccessExpression
                && field.parent().kind() == SyntaxKind::BinaryExpression
                && field.parent().operator_token().kind() == SyntaxKind::EqualsToken
                && self.classes.method(index, &name).is_some()
                && (|| {
                    let call = field.parent().right();
                    if call.kind() != SyntaxKind::CallExpression {
                        return false;
                    }
                    let bind = call.expression();
                    if bind.kind() != SyntaxKind::PropertyAccessExpression {
                        return false;
                    }
                    let method = bind.expression();
                    bind.name().text() == "bind"
                        && method.kind() == SyntaxKind::PropertyAccessExpression
                        && method.expression().kind() == SyntaxKind::ThisKeyword
                        && method.name().text() == name
                        && matches!(
                            call.arguments().into_iter().collect::<Vec<_>>().as_slice(),
                            [argument] if argument.kind() == SyntaxKind::ThisKeyword
                        )
                })()
            {
                // A constructor's own bound-method slot has a live callable
                // identity. It need not inherit the checker's potentially
                // unrepresentable inferred return union as a fixed field ABI.
                Type::Dyn
            } else {
                match self.ty(field.name()) {
                    Ok(ty) => ty,
                    Err(error) => self.class_callback_type(field.name()).ok_or(error)?,
                }
            };
            let ty = if error && matches!(name.as_str(), "name" | "message") {
                ty
            } else {
                if error && matches!(ty, Type::Func { .. }) {
                    return Err(self.refuse(field, "class field type is not ported"));
                }
                // Unit-only fields still define an enumerable own property in
                // JavaScript, but a unit has no standalone Rust storage slot.
                // Give that slot an unreachable numeric payload arm, exactly
                // like an uninitialized local, so the active tag remains the
                // source `undefined`/`null` value and field presence survives.
                let mut arms = match ty {
                    Type::Void | Type::Undefined => {
                        let Type::Union { union_id } =
                            self.undefined_storage_type(Type::F64, field)?
                        else {
                            unreachable!("undefined class field storage")
                        };
                        self.unions[union_id].arms.clone()
                    }
                    Type::Null => vec![Type::F64, Type::Null],
                    Type::Union { union_id } => self.unions[union_id].arms.clone(),
                    ty => vec![ty],
                };
                arms.push(Type::Undefined);
                self.intern_union(arms).ok_or_else(|| {
                    self.refuse(field, "class field has no undefined representation")
                })?
            };
            if let Some(inherited) = layout.fields.iter().find(|f| f.name == name) {
                // A JavaScript subclass assigning `this._step = 1` writes the
                // inherited own property; it does not declare a new field.
                // Keep the inherited slot (writes coerce to it at each site).
                if inherited.r#type != ty && !parameter_abi::is_javascript(field) {
                    return Err(self.refuse(
                        field,
                        "field override layout/undefined initialization is not ported",
                    ));
                }
            } else {
                // `this.name` in a JavaScript base that declares no such field
                // gives the base an erased slot later. The subclass field is
                // that same property, so it takes the erased layout now.
                let ty = if parameter_abi::is_javascript(field)
                    && self.base_class_refers_to(definition.base, &name)
                {
                    Type::Dyn
                } else {
                    ty
                };
                layout.fields.push(ir::Field { name, r#type: ty });
            }
        }
        layout.method_names = definition
            .node
            .members()
            .into_iter()
            .filter(|member| {
                matches!(
                    member.kind(),
                    SyntaxKind::MethodDeclaration
                        | SyntaxKind::GetAccessor
                        | SyntaxKind::SetAccessor
                ) && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                    && !matches!(
                        member.name().kind(),
                        SyntaxKind::ComputedPropertyName | SyntaxKind::PrivateIdentifier
                    )
            })
            .map(|member| member.name().text().to_string())
            .collect();
        let mut seen = HashSet::new();
        layout.method_names.retain(|name| seen.insert(name.clone()));
        for member in definition.node.members() {
            if !static_methods::named_static(member) {
                continue;
            }
            let name = member.name().text();
            let names = &mut layout.static_names;
            let position = names
                .iter()
                .position(|declared| declared.name == name)
                .unwrap_or_else(|| {
                    names.push(ir::StaticMember {
                        name: name.to_string(),
                        getter: false,
                        setter: false,
                    });
                    names.len() - 1
                });
            let declared = &mut names[position];
            match member.kind() {
                SyntaxKind::GetAccessor => declared.getter = true,
                SyntaxKind::SetAccessor => declared.setter = true,
                _ => (declared.getter, declared.setter) = (false, false),
            }
        }
        for member in definition.node.members() {
            if matches!(
                member.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
            ) && member.name().kind() == SyntaxKind::ComputedPropertyName
                && !member.modifier_flags().intersects(ModifierFlags::STATIC)
            {
                let key_node = member.name().expression();
                let Some(key) = self.member_symbol_key(member.name()) else {
                    return Err(self.refuse(
                        member,
                        &format!(
                            "computed class symbol method key has no stable native identity: {}",
                            key_node.text()
                        ),
                    ));
                };
                // Repeated definitions replace the descriptor without changing its key.
                if !layout.symbol_methods.iter().any(|method| method.key == key) {
                    layout.symbol_methods.push(ir::SymbolMethod {
                        key,
                        getter: member.kind() == SyntaxKind::GetAccessor,
                        function: None,
                    });
                }
            }
        }
        self.classes.layouts[index] = Some(layout.into());
        Ok(())
    }

    /// Register the native TextEncoder/TextDecoder class (`name`).
    pub(super) fn codec_class(&mut self, name: &str) -> usize {
        let name = name.to_string();
        let ir_name = format!("native_builtin_{name}");
        self.classes
            .definitions
            .iter()
            .position(|d| d.name == ir_name)
            .unwrap_or_else(|| {
                let index = self.classes.definitions.len();
                self.classes.definitions.push(Definition {
                    node: Node::NIL,
                    name: ir_name.clone(),
                    file: "<builtin>".into(),
                    base: None,
                    resolved: true,
                    resolving: false,
                    signature: None,
                    token: None,
                    captures: Vec::new(),
                });
                self.classes.layouts.push(Some(ir::Class {
                    name: ir_name,
                    js_name: name.clone(),
                    runtime: false,
                    base: None,
                    fields: if name == "TextDecoder" {
                        vec![
                            ir::Field {
                                name: codecs::TEXT_DECODER_FATAL.into(),
                                r#type: Type::Dyn,
                            },
                            ir::Field {
                                name: codecs::TEXT_DECODER_IGNORE_BOM.into(),
                                r#type: Type::Dyn,
                            },
                            ir::Field {
                                name: codecs::TEXT_DECODER_HANDLE.into(),
                                r#type: Type::Dyn,
                            },
                            ir::Field {
                                name: codecs::TEXT_DECODER_ENCODING.into(),
                                r#type: Type::Dyn,
                            },
                        ]
                    } else {
                        vec![]
                    },
                    captures: vec![],
                    methods: vec![],
                    symbol_methods: vec![],
                    symbol_brand: None,
                    static_names: vec![],
                    method_names: if name == "TextEncoder" {
                        vec!["encode".into(), "encodeInto".into()]
                    } else {
                        vec!["decode".into()]
                    },
                    loc: Loc {
                        file: "<builtin>".into(),
                        start: 0,
                        end: 0,
                    },
                }));
                index
            })
    }

    /// An interface that a class `implements` can hold that class's
    /// instances, whose identity, methods and accessors a closed record view
    /// cannot carry. Represent such interface types by the owning value.
    pub(in crate::frontend) fn inventory_implemented_interfaces(&mut self, files: &[Node]) {
        fn visit(lowerer: &mut Lowerer<'_>, node: Node) {
            if matches!(
                node.kind(),
                SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
            ) {
                for clause in node.heritage_clauses().nodes() {
                    if clause.token() != SyntaxKind::ImplementsKeyword {
                        continue;
                    }
                    for reference in clause.types().nodes() {
                        let checked = lowerer.checker.get_type_at_location(reference);
                        lowerer.data_types.insert(checked);
                        let symbol = lowerer.checker.ty(checked).symbol();
                        if symbol.0 != 0 {
                            let declared = lowerer.checker.get_declared_type_of_symbol(symbol);
                            lowerer.data_types.insert(declared);
                        }
                    }
                }
            }
            // `(node as TextNode).value` on a base `ASTNode` (Recker's template
            // engine): a downcast between interfaces needs the value's own
            // fields, which a closed base record view would drop. Both the
            // base and the derived interface hold owning values.
            if matches!(
                node.kind(),
                SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression
            ) {
                // Only program-declared interfaces: standard-library ones
                // (Array, DOM Node/HTMLElement, iterators) keep their native
                // representations, and classes keep their nominal layouts.
                let interface_declared = |lowerer: &mut Lowerer<'_>, id: TypeId| {
                    let symbol = lowerer.checker.ty(id).symbol();
                    if symbol.0 == 0 {
                        return None;
                    }
                    let data = lowerer.checker.sym(symbol);
                    let user_interface = data.flags.intersects(SymbolFlags::INTERFACE)
                        && !data.flags.intersects(SymbolFlags::CLASS)
                        && !data.declarations.is_empty()
                        && data.declarations.iter().all(|declaration| {
                            !declaration.is_nil()
                                && declaration.kind() == SyntaxKind::InterfaceDeclaration
                                && crate::project::standard_lib_name(
                                    &source_file_info(get_source_file_of_node(*declaration))
                                        .file_name,
                                )
                                .is_none()
                        });
                    user_interface.then(|| lowerer.checker.get_declared_type_of_symbol(symbol))
                };
                let target = lowerer.checker.get_type_at_location(node);
                let source = lowerer.checker.get_type_at_location(node.expression());
                if let (Some(target), Some(source)) = (
                    interface_declared(lowerer, target),
                    interface_declared(lowerer, source),
                ) && target != source
                {
                    let mut pending = vec![target];
                    let mut seen = HashSet::new();
                    let mut extends = false;
                    while let Some(current) = pending.pop() {
                        if !seen.insert(current) {
                            continue;
                        }
                        for base in lowerer.checker.get_base_types(current).to_vec() {
                            let base = interface_declared(lowerer, base).unwrap_or(base);
                            if base == source {
                                extends = true;
                            }
                            pending.push(base);
                        }
                    }
                    if extends {
                        lowerer.data_types.insert(target);
                        lowerer.data_types.insert(source);
                    }
                }
            }
            // `new (...) => Like`: instances reach the annotation from a
            // runtime constructor value, so `Like` holds owning instances.
            if node.kind() == SyntaxKind::ConstructorType {
                let constructor = lowerer.checker.get_type_from_type_node_exported(node);
                for signature in lowerer.checker.get_signatures_of_type(
                    constructor,
                    source_frontend::prelude::SignatureKind::CONSTRUCT,
                ) {
                    let instance = lowerer.checker.get_return_type_of_signature(signature);
                    lowerer.data_types.insert(instance);
                }
            }
            node.for_each_child(&mut |child| {
                visit(lowerer, child);
                false
            });
        }
        for file in files {
            visit(self, *file);
        }
    }

    /// The declaration catalog projects types in its own lowerer and hands
    /// back records/unions, not its class registry. Register every builtin
    /// class those adopted layouts name so their nominal layouts exist here.
    pub(super) fn register_referenced_builtin_classes(&mut self, site: Node) {
        let mut names = std::collections::BTreeSet::new();
        let mut stack = self
            .records
            .iter()
            .flat_map(|record| record.fields.iter().map(|field| field.r#type.clone()))
            .chain(
                self.records
                    .iter()
                    .filter_map(|record| record.index_value.clone()),
            )
            .chain(
                self.unions
                    .iter()
                    .flat_map(|union| union.arms.iter().cloned()),
            )
            .collect::<Vec<_>>();
        let mut seen = HashSet::new();
        while let Some(ty) = stack.pop() {
            if !seen.insert(ty.clone()) {
                continue;
            }
            match ty {
                Type::Object { class_name } => {
                    names.insert(class_name);
                }
                Type::Func { params, ret, .. } => {
                    stack.extend(params);
                    stack.push(*ret);
                }
                Type::Array { elem } | Type::Set { elem } | Type::Promise { inner: elem } => {
                    stack.push(*elem)
                }
                Type::Map { key, value } => {
                    stack.push(*key);
                    stack.push(*value);
                }
                _ => {}
            }
        }
        for name in names {
            if self.classes.definition_index_for_name(&name).is_some() {
                continue;
            }
            match name.as_str() {
                // A declaration-only field may be the sole reference to a
                // weak collection. The execution graph still needs its layout.
                weak_sets::CLASS => {
                    self.weak_set_class(site);
                }
                weak_maps::CLASS => {
                    self.private_table_constructor(site)
                        .expect("internal weak storage constructor");
                }
                dom_events::CLASS => {
                    self.dom_event_class(site);
                }
                dom_events::TARGET_CLASS => {
                    self.event_target_class(site);
                }
                event_emitters::CLASS => {
                    self.event_emitter_class(site);
                }
                stream if node_streams::is_stream(stream) => {
                    self.node_stream_class(site, stream);
                }
                "native_builtin_TextEncoder" => {
                    self.codec_class("TextEncoder");
                }
                "native_builtin_TextDecoder" => {
                    self.codec_class("TextDecoder");
                }
                _ => {}
            }
        }
    }

    pub(super) fn class_type(&mut self, id: TypeId) -> Option<Type> {
        let constructor = !self
            .checker
            .get_signatures_of_type(id, SignatureKind::CONSTRUCT)
            .is_empty();
        let symbol = self.checker.ty(id).symbol().0;
        let index = self.builtin_class(symbol)?;
        if constructor {
            if self.classes.definitions[index].node.is_nil() {
                return None;
            }
            if !self.classes.layout_active.contains(&index) {
                if self.classes.layout_active.is_empty() {
                    self.layout_class(index).ok()?;
                } else if !self.classes.layout_deferred.contains(&index) {
                    self.classes.layout_deferred.push_back(index);
                }
            }
            return Some(Type::Classval {
                class_name: self.classes.definitions[index].name.clone(),
            });
        }
        if self.classes.layout_active.contains(&index) {
            return Some(self.classes.object(index));
        }
        if self.classes.layout_active.is_empty() {
            self.layout_class(index).ok()?;
        } else if !self.classes.layout_deferred.contains(&index) {
            self.classes.layout_deferred.push_back(index);
        }
        Some(self.classes.object(index))
    }
}

/// The kinds of class member an untyped access can name.
#[derive(Clone, Copy)]
pub(in crate::frontend) enum ErasedMember {
    Method,
    Getter,
    Static,
    StaticSetter,
}
impl ErasedMember {
    fn declares(self, member: Node) -> bool {
        let kind = match self {
            Self::Method => SyntaxKind::MethodDeclaration,
            Self::Getter => SyntaxKind::GetAccessor,
            Self::Static => {
                return static_methods::named_static(member)
                    && member.kind() != SyntaxKind::SetAccessor;
            }
            Self::StaticSetter => {
                return static_methods::named_static(member)
                    && member.kind() == SyntaxKind::SetAccessor;
            }
        };
        member.kind() == kind
            && !member.modifier_flags().intersects(ModifierFlags::STATIC)
            && !matches!(
                member.name().kind(),
                SyntaxKind::ComputedPropertyName | SyntaxKind::PrivateIdentifier
            )
    }
}

mod accessors;
mod async_resources;
mod boxed;
mod brand;
mod constructors;
mod dom_events;
mod event_emitters;
mod function_bases;
mod map_bases;
mod methods;
mod node_console;
mod node_http_agents;
pub(super) mod node_streams;
pub(super) mod origins;
mod private_slots;
mod static_methods;
mod symbol_methods;
mod values;
pub(super) mod weak_sets;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_subclass_checks_follow_only_the_receivers_base_chain() {
        let mut graph = ClassGraph::default();
        for (name, base) in [
            ("Root", None),
            ("Child", Some(0)),
            ("Grandchild", Some(1)),
            ("Sibling", Some(0)),
        ] {
            graph.definitions.push(Definition {
                node: Node::NIL,
                name: name.into(),
                file: String::new(),
                base,
                resolved: true,
                resolving: false,
                signature: None,
                token: None,
                captures: Vec::new(),
            });
        }
        assert!(graph.subclass_at(2, "Grandchild"));
        assert!(graph.subclass_at(2, "Root"));
        assert!(!graph.subclass_at(3, "Child"));
        assert!(!graph.subclass_at(0, "Grandchild"));
        assert!(graph.subclass("Grandchild", "Child"));
        assert!(!graph.subclass("Missing", "Root"));
        // A cycle encountered during layout must still terminate.
        graph.definitions[0].base = Some(2);
        assert!(!graph.subclass_at(1, "Sibling"));
    }
}
