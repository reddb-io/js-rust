//! Plan input slots before caching callable and storage layouts.
use super::*;
use source_frontend::prelude::{SymbolId, get_source_file_of_node};

/// Whether `node` is an argument of a call that may invoke it, as in
/// `list.map(render)`. A helper that only labels its argument does not.
fn callback_argument(node: Node, declaration: &mut dyn FnMut(Node) -> Node) -> bool {
    let call = node.parent();
    if !matches!(
        call.kind(),
        SyntaxKind::CallExpression | SyntaxKind::NewExpression
    ) {
        return false;
    }
    let Some(index) = call.arguments().into_iter().position(|value| value == node) else {
        return false;
    };
    let callee = receivers::reference_node(call.expression());
    if callee.kind() == SyntaxKind::PropertyAccessExpression {
        let owner = receivers::reference_node(callee.expression());
        return owner.kind() != SyntaxKind::Identifier
            || !matches!(owner.text(), "Object" | "Reflect");
    }
    if callee.kind() != SyntaxKind::Identifier {
        return false;
    }
    let declared = declaration(callee);
    if declared.is_nil() {
        return false;
    }
    let function = if declared.kind() == SyntaxKind::VariableDeclaration {
        // `declare var String: StringConstructor` has no function to inspect.
        if declared.initializer().is_nil() {
            return false;
        }
        receivers::reference_node(declared.initializer())
    } else {
        declared
    };
    if !matches!(
        function.kind(),
        SyntaxKind::FunctionDeclaration
            | SyntaxKind::FunctionExpression
            | SyntaxKind::ArrowFunction
    ) || function.body().is_nil()
    {
        return false;
    }
    let Some(parameter) = receivers::parameters(function).get(index).copied() else {
        return false;
    };
    parameter.name().kind() == SyntaxKind::Identifier
        && invokes(function.body(), parameter.name().text())
}

fn invokes(node: Node, name: &str) -> bool {
    if matches!(
        node.kind(),
        SyntaxKind::CallExpression | SyntaxKind::NewExpression
    ) {
        let callee = receivers::reference_node(node.expression());
        if callee.kind() == SyntaxKind::Identifier && callee.text() == name {
            return true;
        }
    }
    let mut found = false;
    node.for_each_child(&mut |child| {
        found |= invokes(child, name);
        found
    });
    found
}

pub(super) fn is_javascript(node: Node) -> bool {
    if node.is_nil() {
        return false;
    }
    let file = source_file_info(get_source_file_of_node(node));
    [".js", ".mjs", ".cjs"]
        .iter()
        .any(|ext| file.file_name.ends_with(ext))
}

fn collect(
    node: Node,
    functions: &mut Vec<Node>,
    calls: &mut Vec<Node>,
    assignments: &mut Vec<Node>,
) {
    if matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration
            | SyntaxKind::FunctionExpression
            | SyntaxKind::ArrowFunction
            | SyntaxKind::MethodDeclaration
            | SyntaxKind::Constructor
    ) {
        functions.push(node);
    }
    if matches!(
        node.kind(),
        SyntaxKind::CallExpression | SyntaxKind::NewExpression
    ) {
        calls.push(node);
    }
    if node.kind() == SyntaxKind::BinaryExpression
        && node.operator_token().kind() == SyntaxKind::EqualsToken
        && node.left().kind() == SyntaxKind::Identifier
    {
        assignments.push(node);
    }
    node.for_each_child(&mut |child| {
        collect(child, functions, calls, assignments);
        false
    });
}

pub(super) fn collect_returns(node: Node, returns: &mut Vec<Node>) {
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
    if node.kind() == SyntaxKind::ReturnStatement {
        returns.push(node.expression());
        return;
    }
    node.for_each_child(&mut |child| {
        collect_returns(child, returns);
        false
    });
}

impl Lowerer<'_> {
    // TypeScript can describe a class receiver with a polymorphic `this`
    // type parameter. Resolve its owner through arrows only. A nested
    // ordinary function or a static method has its own receiver.
    fn instance_this_argument(&mut self, reference: Node) -> bool {
        if reference.kind() != SyntaxKind::ThisKeyword {
            return false;
        }
        let mut owner = reference.parent();
        while !owner.is_nil() {
            match owner.kind() {
                SyntaxKind::FunctionDeclaration | SyntaxKind::FunctionExpression => return false,
                SyntaxKind::MethodDeclaration
                | SyntaxKind::Constructor
                | SyntaxKind::GetAccessor
                | SyntaxKind::SetAccessor => {
                    let class = owner.parent();
                    return !owner.modifier_flags().intersects(ModifierFlags::STATIC)
                        && matches!(
                            class.kind(),
                            SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                        )
                        && !class.name().is_nil()
                        && self.source_class_name(class.name()).is_some();
                }
                SyntaxKind::ClassExpression | SyntaxKind::ClassDeclaration => return false,
                _ => owner = owner.parent(),
            }
        }
        false
    }

    fn structural_record_parameter_abi(&self, ty: &Type) -> bool {
        match ty {
            Type::Record { .. } => true,
            Type::Union { union_id } => {
                let arms = &self.unions[*union_id].arms;
                arms.iter().any(|arm| matches!(arm, Type::Record { .. }))
                    && arms.iter().all(|arm| {
                        matches!(
                            arm,
                            Type::Record { .. } | Type::Null | Type::Undefined | Type::Void
                        )
                    })
            }
            _ => false,
        }
    }

    fn structural_record_result_abi(&self, ty: &Type) -> bool {
        match ty {
            Type::Promise { inner } => self.structural_record_parameter_abi(inner),
            other => self.structural_record_parameter_abi(other),
        }
    }

    fn nominal_object_result_abi(&self, ty: &Type) -> bool {
        match ty {
            Type::Object { .. } => true,
            Type::Union { union_id } => {
                let arms = &self.unions[*union_id].arms;
                arms.iter().any(|arm| matches!(arm, Type::Object { .. }))
                    && arms.iter().all(|arm| {
                        matches!(
                            arm,
                            Type::Object { .. } | Type::Null | Type::Undefined | Type::Void
                        )
                    })
            }
            _ => false,
        }
    }

    /// A returned parameter is still the caller's object. An assertion cannot
    /// install missing fields, and an alias can keep writing to an `any` slot
    /// after the function has returned a narrower view of it.
    pub(super) fn validate_record_parameter_return(
        &mut self,
        function: Node,
        result: &Type,
    ) -> Result<(), String> {
        let Type::Record { shape_id } = *result else {
            return Ok(());
        };
        if function.kind() != SyntaxKind::FunctionDeclaration
            || function.body().is_nil()
            || function.type_().is_nil()
            || !function.asterisk_token().is_nil()
            || function.modifier_flags().intersects(ModifierFlags::ASYNC)
            || is_javascript(function)
            || self.records[shape_id].tuple
            || self.records[shape_id].index_value.is_some()
            || self.callables.contains_key(&shape_id)
        {
            return Ok(());
        }
        // A body with guards or writes can establish additional facts. Only
        // a direct forwarding return has no other evidence for the view.
        let statements = function.body().statements();
        if statements.len() != 1 || statements.get(0).kind() != SyntaxKind::ReturnStatement {
            return Ok(());
        }
        let value = statements.get(0).expression();
        let source = primitives::primitive_source(value);
        if source.is_nil() || source.kind() != SyntaxKind::Identifier {
            return Ok(());
        }
        let symbol = self.symbol(source);
        if symbol == 0 {
            return Ok(());
        }
        let parameter = self.checker.sym(SymbolId(symbol)).value_declaration;
        if parameter.is_nil()
            || parameter.kind() != SyntaxKind::Parameter
            || parameter.parent() != function
        {
            return Ok(());
        }
        let input = self.checker.get_type_at_location(parameter.name());
        if !self.checker.ty(input).flags.intersects(TypeFlags::OBJECT)
            || !self.checker.get_index_infos_of_type(input).is_empty()
        {
            return Ok(());
        }
        let properties = self.checker.get_properties_of_type(input).to_vec();
        for field in &self.records[shape_id].fields {
            if !matches!(
                field.r#type,
                Type::F64 | Type::Bool | Type::String | Type::Bigint | Type::Symbol
            ) {
                continue;
            }
            let property = properties
                .iter()
                .find(|id| self.checker.sym(**id).name.as_ref() == field.name.as_str());
            let unproved = if let Some(property) = property {
                let ty = self.checker.get_type_of_symbol(*property);
                self.checker
                    .ty(ty)
                    .flags
                    .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN)
            } else {
                source != value
            };
            if unproved {
                return Err(self.refuse(
                    value,
                    &format!("returned parameter cannot guarantee field {:?}", field.name),
                ));
            }
        }
        Ok(())
    }

    fn source_sequence_may_fall_through(&mut self, statements: Vec<Node>) -> bool {
        let mut reachable = true;
        for statement in statements {
            if !reachable {
                break;
            }
            reachable = self.source_statement_may_fall_through(statement);
        }
        reachable
    }

    fn source_statement_may_fall_through(&mut self, statement: Node) -> bool {
        match statement.kind() {
            SyntaxKind::ReturnStatement | SyntaxKind::ThrowStatement => false,
            SyntaxKind::Block => {
                self.source_sequence_may_fall_through(statement.statements().into_iter().collect())
            }
            SyntaxKind::IfStatement => {
                let then_falls = self.source_statement_may_fall_through(statement.then_statement());
                let else_statement = statement.else_statement();
                else_statement.is_nil()
                    || then_falls
                    || self.source_statement_may_fall_through(else_statement)
            }
            SyntaxKind::SwitchStatement => {
                let clauses = statement.case_block().clauses().nodes();
                let has_default = clauses
                    .into_iter()
                    .any(|clause| clause.kind() == SyntaxKind::DefaultClause);
                if !has_default && !self.exhaustive_literal_switch(statement) {
                    return true;
                }
                let mut tail_falls = true;
                let mut some_entry_falls = false;
                for clause in clauses.into_iter().rev() {
                    let body = clause.statements().into_iter().collect::<Vec<_>>();
                    // A break completes the switch normally. Be conservative
                    // about nested control flow; widening an actually absent
                    // result is safer than erasing JavaScript undefined.
                    if body
                        .iter()
                        .any(|node| node.kind() == SyntaxKind::BreakStatement)
                    {
                        return true;
                    }
                    let entry_falls = self.source_sequence_may_fall_through(body) && tail_falls;
                    some_entry_falls |= entry_falls;
                    tail_falls = entry_falls;
                }
                some_entry_falls
            }
            _ => true,
        }
    }

    // A JSDoc boolean result does not convert the first operand of && or ||.
    // In plain JS, for example, a guard can hand back 0, "" or undefined.
    // Keep those values intact for dynamic callers and only check a boolean
    // when the caller actually requests a boolean view.
    pub(super) fn returns_dynamic_operand(&mut self, function: Node) -> bool {
        if !is_javascript(function)
            || !matches!(
                function.kind(),
                SyntaxKind::FunctionExpression
                    | SyntaxKind::FunctionDeclaration
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
            )
            || function.body().is_nil()
        {
            return false;
        }
        let mut returns = Vec::new();
        if function.body().kind() == SyntaxKind::Block {
            collect_returns(function.body(), &mut returns);
        } else {
            returns.push(function.body());
        }
        returns.into_iter().any(|value| {
            if value.is_nil() {
                return false;
            }
            let value = primitives::primitive_source(value);
            if value.kind() != SyntaxKind::BinaryExpression
                || !matches!(
                    value.operator_token().kind(),
                    SyntaxKind::AmpersandAmpersandToken | SyntaxKind::BarBarToken
                )
            {
                return false;
            }
            let left = self.checker.get_type_at_location(value.left());
            self.checker
                .ty(left)
                .flags
                .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN)
        })
    }

    pub(super) fn function_may_return_absent(&mut self, function: Node) -> bool {
        if function.body().is_nil() {
            return false;
        }
        let mut returns = Vec::new();
        collect_returns(function.body(), &mut returns);
        let explicit_absence = returns
            .into_iter()
            .any(|value| self.argument_may_be_absent(value, &mut HashSet::new()));
        explicit_absence
            || self.source_sequence_may_fall_through(
                function.body().statements().into_iter().collect(),
            )
    }

    pub(super) fn function_absence_kinds(&mut self, function: Node) -> (bool, bool) {
        if function.body().is_nil() {
            return (false, false);
        }
        let mut returns = Vec::new();
        collect_returns(function.body(), &mut returns);
        let mut null = false;
        let mut undefined = false;
        while let Some(value) = returns.pop() {
            if value.is_nil() {
                undefined = true;
                continue;
            }
            let value = receivers::reference_node(value);
            if value.kind() == SyntaxKind::ConditionalExpression {
                returns.push(value.when_true());
                returns.push(value.when_false());
                continue;
            }
            null |= value.kind() == SyntaxKind::NullKeyword;
            undefined |= value.kind() == SyntaxKind::VoidExpression
                || value.kind() == SyntaxKind::Identifier
                    && value.text() == "undefined"
                    && self.symbol(value) == 0;
            if !null && !undefined && self.argument_may_be_absent(value, &mut HashSet::new()) {
                // Propagated absence without a visible literal is normally an
                // omitted/undefined channel. A checker union which contains
                // null already survives type_id and does not need this hint.
                undefined = true;
            }
        }
        undefined |= self
            .source_sequence_may_fall_through(function.body().statements().into_iter().collect());
        (null, undefined)
    }

    fn collect_escaping_private_functions(
        &mut self,
        node: Node,
        targets: &HashSet<u32>,
        escaping: &mut HashSet<u32>,
    ) {
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if targets.contains(&symbol) {
                let parent = node.parent();
                let declaration_name = matches!(
                    parent.kind(),
                    SyntaxKind::FunctionDeclaration
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::MethodDeclaration
                        | SyntaxKind::ClassDeclaration
                        | SyntaxKind::ClassExpression
                ) && parent.name() == node;
                let direct_call = matches!(
                    parent.kind(),
                    SyntaxKind::CallExpression | SyntaxKind::NewExpression
                ) && receivers::reference_node(parent.expression()) == node;
                let direct_member_call = parent.kind() == SyntaxKind::PropertyAccessExpression
                    && parent.name() == node
                    && matches!(
                        parent.parent().kind(),
                        SyntaxKind::CallExpression | SyntaxKind::NewExpression
                    )
                    && receivers::reference_node(parent.parent().expression()) == parent;
                let static_module_alias = matches!(
                    parent.kind(),
                    SyntaxKind::ImportSpecifier | SyntaxKind::ExportSpecifier
                );
                if !declaration_name && !direct_call && !direct_member_call && !static_module_alias
                {
                    escaping.insert(symbol);
                    if callback_argument(node, &mut |callee| match self.symbol(callee) {
                        0 => Node::NIL,
                        symbol => self.checker.sym(SymbolId(symbol)).value_declaration,
                    }) {
                        self.js_callbacks.insert(symbol);
                    }
                }
            }
        }
        node.for_each_child(&mut |child| {
            self.collect_escaping_private_functions(child, targets, escaping);
            false
        });
    }

    fn planned_argument_type_inner(&mut self, node: Node, seen: &mut HashSet<u32>) -> Option<Type> {
        let planned = self.planned_present_type(node, seen)?;
        Some(match self.cleared_reference(node) {
            Some(missing) => self.nullable_type(planned, missing),
            None => planned,
        })
    }

    fn planned_present_type(&mut self, node: Node, seen: &mut HashSet<u32>) -> Option<Type> {
        let node = receivers::reference_node(node);
        if node.is_nil() {
            return None;
        }
        if self.reassigned_reference(node) {
            return Some(Type::Dyn);
        }
        // Stable ownership plans outrank an `any` checker projection. This is
        // what lets a private JS helper forward a source-class instance through
        // one or more unannotated parameters without erasing its methods (and,
        // in particular, generator channels).
        if node.kind() == SyntaxKind::PropertyAccessExpression
            && node.name().text() == "prototype"
            && is_javascript(node)
        {
            return Some(Type::Dyn);
        }
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if symbol != 0 {
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && is_javascript(declaration)
                    && !declaration.initializer().is_nil()
                {
                    let initial = receivers::reference_node(declaration.initializer());
                    if initial.kind() == SyntaxKind::PropertyAccessExpression
                        && initial.name().text() == "prototype"
                    {
                        return Some(Type::Dyn);
                    }
                }
            }
            if let Some(ty) = self.js_parameter_types.get(&symbol) {
                return Some(ty.clone());
            }
            if let Some(ty) = self.planned_local_storage.get(&symbol) {
                return Some(ty.clone());
            }
            if symbol != 0 {
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && !declaration.initializer().is_nil()
                {
                    let initial = receivers::reference_node(declaration.initializer());
                    if initial.kind() == SyntaxKind::NewExpression
                        && let Some(class_name) =
                            self.source_constructed_class_name(initial.expression())
                    {
                        return Some(Type::Object { class_name });
                    }
                }
            }
        }
        if node.kind() == SyntaxKind::NewExpression
            && let Some(class_name) = self.source_constructed_class_name(node.expression())
        {
            return Some(Type::Object { class_name });
        }
        let checked = self.checker.get_type_at_location(node);
        let checker_erased = self
            .checker
            .ty(checked)
            .flags
            .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN);
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if symbol != 0 && seen.insert(symbol) {
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && is_javascript(declaration)
                    && declaration.type_().is_nil()
                    && !declaration.initializer().is_nil()
                    && declaration.parent().kind() == SyntaxKind::VariableDeclarationList
                    && !declaration.parent().flags().intersects(NodeFlags::CONST)
                {
                    let initial = receivers::reference_node(declaration.initializer());
                    if matches!(self.ty(initial).ok(), Some(Type::Null | Type::Undefined)) {
                        // A mutable JS cell initialized with a nullish sentinel
                        // has no useful argument ABI until all of its writes are
                        // considered. Treat it as the owning dynamic value here;
                        // freezing a callee parameter to `undefined` would make
                        // later object writes impossible to pass.
                        return Some(Type::Dyn);
                    }
                }
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && !declaration.initializer().is_nil()
                    && let Some(ty) =
                        self.planned_argument_type_inner(declaration.initializer(), seen)
                {
                    return Some(ty);
                }
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::BindingElement
                    && declaration.parent().kind() == SyntaxKind::ObjectBindingPattern
                {
                    let owner = declaration.parent().parent();
                    if owner.kind() == SyntaxKind::VariableDeclaration
                        && !owner.initializer().is_nil()
                        && let Some(source) =
                            self.planned_argument_type_inner(owner.initializer(), seen)
                    {
                        let name = if declaration.property_name().is_nil() {
                            declaration.name().text()
                        } else {
                            declaration.property_name().text()
                        };
                        let field = |shape_id: usize| {
                            self.records[shape_id]
                                .fields
                                .iter()
                                .find(|field| field.name == name)
                                .map(|field| field.r#type.clone())
                        };
                        let projected = match source {
                            Type::Record { shape_id } => field(shape_id),
                            Type::Union { union_id } => {
                                let mut projected = None;
                                let mut valid = true;
                                for arm in self.unions[union_id].arms.clone() {
                                    let Type::Record { shape_id } = arm else {
                                        valid = false;
                                        break;
                                    };
                                    let Some(value) = field(shape_id) else {
                                        valid = false;
                                        break;
                                    };
                                    if projected.as_ref().is_some_and(|ty| *ty != value) {
                                        valid = false;
                                        break;
                                    }
                                    projected = Some(value);
                                }
                                valid.then_some(projected).flatten()
                            }
                            _ => None,
                        };
                        if projected.is_some() {
                            return projected;
                        }
                    }
                }
            }
        }
        if node.kind() == SyntaxKind::CallExpression {
            if let Some(ty) = self.planned_class_method_call_result(node) {
                return Some(ty);
            }
            let callee = receivers::reference_node(node.expression());
            if callee.kind() == SyntaxKind::Identifier {
                let symbol = self.symbol(callee);
                if symbol != 0 {
                    if let Some(function) = self.functions.source_node(symbol) {
                        if let Some(ty) = self.declared(function).and_then(|hint| hint.ret.clone())
                        {
                            return Some(ty);
                        }
                        let signature = self.checker.get_signature_from_declaration(function);
                        if signature.0 != 0 {
                            let result = self.checker.get_return_type_of_signature(signature);
                            if let Some(ty) = self.type_id(result) {
                                return Some(ty);
                            }
                        }
                    }
                    let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                    if !declaration.is_nil()
                        && let Some(ty) =
                            self.declared(declaration).and_then(|hint| hint.ret.clone())
                    {
                        // JavaScript implementations with TypeScript overloads
                        // own the union of every declared result, while the
                        // checker resolves each call site to one overload. Use
                        // that selected arm for contextual parameter planning;
                        // the emitted call still owns the union and `coerce`
                        // performs the checked tag projection at the boundary.
                        if let Type::Union { union_id } = &ty
                            && let Ok(resolved) = self.ty(node)
                            && self.unions[*union_id].arms.contains(&resolved)
                        {
                            return Some(resolved);
                        }
                        // An erased declaration hint is only an ownership ABI;
                        // it must not hide a concrete checker result needed to
                        // plan the receiving parameter (notably JS overload
                        // implementations that return sync/async generators).
                        if ty == Type::Dyn
                            && let Ok(resolved) = self.ty(node)
                            && resolved != Type::Dyn
                        {
                            return Some(resolved);
                        }
                        return Some(ty);
                    }
                }
            }
        }
        if node.kind() == SyntaxKind::ArrayLiteralExpression {
            let mut elements = Vec::new();
            for element in node.elements() {
                if element.kind() == SyntaxKind::SpreadElement {
                    return None;
                }
                elements.push(self.planned_argument_type_inner(element, seen)?);
            }
            let element = self.intern_union(elements)?;
            return Some(Type::Array {
                elem: Box::new(element),
            });
        }
        if node.kind() == SyntaxKind::PropertyAccessExpression && node.name().text() == "length" {
            let receiver = self.planned_argument_type_inner(node.expression(), seen)?;
            if matches!(
                receiver,
                Type::Array { .. } | Type::Bytes { .. } | Type::String
            ) {
                return Some(Type::F64);
            }
        }
        if node.kind() == SyntaxKind::PropertyAccessExpression {
            let receiver = receivers::reference_node(node.expression());
            if receiver.kind() == SyntaxKind::Identifier {
                let symbol = self.symbol(receiver);
                let owner = self
                    .contextual_record_storage
                    .get(&symbol)
                    .cloned()
                    .or_else(|| self.planned_local_storage.get(&symbol).cloned())
                    .or_else(|| self.var_types.get(&symbol).cloned())
                    .or_else(|| self.module_vars.get(&symbol).cloned());
                if let Some(Type::Record { shape_id }) = owner
                    && let Some(field) = self.records[shape_id]
                        .fields
                        .iter()
                        .find(|field| field.name == node.name().text())
                {
                    return Some(field.r#type.clone());
                }
            }
        }
        if node.kind() == SyntaxKind::BinaryExpression
            && matches!(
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
            )
        {
            let left = self.planned_argument_type_inner(node.left(), &mut seen.clone())?;
            let right = self.planned_argument_type_inner(node.right(), seen)?;
            if left == Type::F64 && right == Type::F64 {
                return Some(Type::F64);
            }
            if left == Type::Bigint
                && right == Type::Bigint
                && node.operator_token().kind()
                    != SyntaxKind::GreaterThanGreaterThanGreaterThanToken
            {
                return Some(Type::Bigint);
            }
            return None;
        }
        if node.kind() == SyntaxKind::ConditionalExpression {
            let when_true =
                self.planned_argument_type_inner(node.when_true(), &mut seen.clone())?;
            let when_false = self.planned_argument_type_inner(node.when_false(), seen)?;
            return (when_true == when_false).then_some(when_true);
        }
        if checker_erased {
            // Structured expressions above may recover a stable contract from
            // closed-world parameter plans even when the JS checker reports
            // `any` for the whole expression (for example `8 + data.length`).
            // Every other erased projection remains an owning dynamic value;
            // a transient checker use must not freeze its callee ABI.
            return Some(Type::Dyn);
        }
        self.ty(node).ok().filter(|ty| *ty != Type::Dyn)
    }

    pub(super) fn planned_argument_type(&mut self, node: Node) -> Option<Type> {
        self.planned_argument_type_inner(node, &mut HashSet::new())
            .filter(|ty| !matches!(ty, Type::Null | Type::Undefined | Type::Void))
    }

    fn asserted_array_binding_argument(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::NonNullExpression {
            return false;
        }
        let source = primitives::primitive_source(node);
        if source.kind() != SyntaxKind::Identifier {
            return false;
        }
        let symbol = self.symbol(source);
        if symbol == 0 {
            return false;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        !declaration.is_nil()
            && declaration.kind() == SyntaxKind::BindingElement
            && declaration.parent().kind() == SyntaxKind::ArrayBindingPattern
            && declaration.initializer().is_nil()
            && declaration.dot_dot_dot_token().is_nil()
    }

    pub(super) fn guarded_truthy_call_argument(&mut self, argument: Node, target: &Type) -> bool {
        if argument.kind() != SyntaxKind::Identifier {
            return false;
        }
        let call = argument.parent();
        if call.kind() != SyntaxKind::CallExpression
            || call.expression().kind() != SyntaxKind::Identifier
            || call.arguments().into_iter().next() != Some(argument)
        {
            return false;
        }
        let symbol = self.symbol(argument);
        let binding = self
            .bindings
            .get(&symbol)
            .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
            .cloned();
        let prior_return_guard = (|| {
            let binding = binding.as_ref()?;
            if symbol == 0 || binding.mutable || !self.var_defined.contains(&symbol) {
                return None;
            }
            let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
            if declaration.is_nil()
                || declaration.kind() != SyntaxKind::VariableDeclaration
                || !declaration.parent().flags().contains(NodeFlags::CONST)
            {
                return None;
            }
            let mut statement = call;
            while !statement.parent().is_nil() && statement.parent().kind() != SyntaxKind::Block {
                statement = statement.parent();
                if matches!(
                    statement.kind(),
                    SyntaxKind::FunctionDeclaration
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::ArrowFunction
                ) {
                    return None;
                }
            }
            let block = statement.parent();
            if block.is_nil() {
                return None;
            }
            let statements = block.statements().into_iter().collect::<Vec<_>>();
            let position = statements
                .iter()
                .position(|candidate| *candidate == statement)?;
            let guard = *statements.get(position.checked_sub(1)?)?;
            if guard.kind() != SyntaxKind::IfStatement || !guard.else_statement().is_nil() {
                return None;
            }
            let condition = receivers::reference_node(guard.expression());
            if condition.kind() != SyntaxKind::PrefixUnaryExpression
                || condition.operator() != SyntaxKind::ExclamationToken
            {
                return None;
            }
            let tested = receivers::reference_node(condition.operand());
            if tested.kind() != SyntaxKind::Identifier || self.symbol(tested) != symbol {
                return None;
            }
            let then = guard.then_statement();
            let exits = then.kind() == SyntaxKind::ReturnStatement
                || (then.kind() == SyntaxKind::Block
                    && then.statements().len() == 1
                    && then.statements().get(0).kind() == SyntaxKind::ReturnStatement);
            exits.then_some(binding.r#type.clone())
        })();
        if let Some(Type::Union { union_id }) = prior_return_guard {
            let arms = &self.unions[union_id].arms;
            let present = arms
                .iter()
                .filter(|arm| !matches!(arm, Type::Null | Type::Undefined | Type::Void))
                .collect::<Vec<_>>();
            if !present.is_empty()
                && present.len() < arms.len()
                && present.into_iter().all(|arm| {
                    matches!(
                        arm,
                        Type::String | Type::F64 | Type::Bool | Type::Bigint | Type::Symbol
                    ) && self.contextual_result_compatible(arm, target)
                })
            {
                return true;
            }
        }
        let parent = call.parent();
        let condition = if parent.kind() == SyntaxKind::BinaryExpression
            && parent.operator_token().kind() == SyntaxKind::AmpersandAmpersandToken
            && parent.right() == call
        {
            parent.left()
        } else if parent.kind() == SyntaxKind::ConditionalExpression && parent.when_true() == call {
            parent.condition()
        } else {
            return false;
        };
        let condition = receivers::reference_node(condition);
        if symbol == 0
            || condition.kind() != SyntaxKind::Identifier
            || self.symbol(condition) != symbol
            || !(self.bindings.contains_key(&symbol)
                || self.outer.iter().any(|scope| scope.contains_key(&symbol)))
        {
            return false;
        }
        let Some(Type::Union { union_id }) = self.planned_argument_type(argument) else {
            return false;
        };
        let arms = &self.unions[union_id].arms;
        let present = arms
            .iter()
            .filter(|arm| !matches!(arm, Type::Null | Type::Undefined | Type::Void))
            .collect::<Vec<_>>();
        !present.is_empty()
            && present.len() < arms.len()
            && present
                .into_iter()
                .all(|arm| self.contextual_result_compatible(arm, target))
    }

    /// Modules reached through package JavaScript can be linked after the
    /// initial whole-program ABI pass. At demand time, recover one private
    /// parameter contract from every direct call in its own source module.
    /// Disagreement and spreads leave the contract unresolved. Omitted or
    /// undefined defaulted arguments do not constrain the input contract.
    pub(super) fn late_parameter_type(&mut self, parameter: Node) -> Option<Type> {
        let initializer = receivers::reference_node(parameter.initializer());
        if !initializer.is_nil()
            && initializer.kind() == SyntaxKind::ObjectLiteralExpression
            && initializer.properties().is_empty()
        {
            let checked = self.checker.get_type_at_location(parameter);
            if let Some(contract @ Type::Union { union_id }) = self.type_id(checked) {
                let records = self.unions[union_id]
                    .arms
                    .iter()
                    .filter_map(|arm| match arm {
                        Type::Record { shape_id } if !self.records[*shape_id].fields.is_empty() => {
                            Some(*shape_id)
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let only_record_or_undefined = self.unions[union_id]
                    .arms
                    .iter()
                    .all(|arm| matches!(arm, Type::Record { .. } | Type::Undefined));
                if records.len() == 1 && only_record_or_undefined {
                    // A documented options parameter such as `@param
                    // {Options} [options]` owns a non-empty optional-record
                    // contract. Its `{}` default must retain that ABI instead
                    // of specializing the function to one concrete call-site
                    // literal whose fields all happen to be present.
                    let symbol = self.parameter_symbol(parameter);
                    self.js_parameter_types.insert(symbol, contract.clone());
                    return Some(contract);
                }
            }
        }
        let mut seen = HashSet::new();
        let mut inferred = None;
        if !self.collect_late_parameter_type(parameter, &mut seen, &mut inferred) {
            return None;
        }
        let ty = inferred?;
        let symbol = self.parameter_symbol(parameter);
        // `callback = null` in the body (undici's connect releases its
        // callback): the slot holds null beside every caller's value.
        let ty = if !matches!(ty, Type::Dyn | Type::Null)
            && self.parameter_assigned_null(parameter, symbol)
        {
            let mut arms = match &ty {
                Type::Union { union_id } => self.unions[*union_id].arms.clone(),
                other => vec![other.clone()],
            };
            if !arms.contains(&Type::Null) {
                arms.push(Type::Null);
            }
            self.intern_union(arms)?
        } else {
            ty
        };
        self.js_parameter_types.insert(symbol, ty.clone());
        Some(ty)
    }

    // An inferred primitive ABI from one call site must not erase an
    // implementation branch that handles an array, including a user-defined
    // predicate. Check the symbol and its flow type, not the predicate name.
    pub(super) fn parameter_has_array_view(&mut self, parameter: Node) -> bool {
        let symbol = self.parameter_symbol(parameter);
        if symbol == 0 {
            return false;
        }
        fn visit(lowerer: &mut Lowerer<'_>, node: Node, symbol: u32) -> bool {
            if node.is_nil() {
                return false;
            }
            if node.kind() == SyntaxKind::PropertyAccessExpression {
                let receiver = receivers::reference_node(node.expression());
                if receiver.kind() == SyntaxKind::Identifier && lowerer.symbol(receiver) == symbol {
                    let ty = lowerer.checker.get_type_at_location(receiver);
                    if lowerer.checker.is_array_type(ty) {
                        return true;
                    }
                }
            }
            let mut found = false;
            node.for_each_child(&mut |child| {
                found = visit(lowerer, child, symbol);
                found
            });
            found
        }
        visit(self, parameter.parent().body(), symbol)
    }

    /// Follow parameter-to-parameter forwarding until reaching represented
    /// call arguments. A cycle is harmless when another edge anchors it to a
    /// concrete type; an erased non-parameter edge remains ambiguous.
    fn collect_late_parameter_type(
        &mut self,
        parameter: Node,
        seen: &mut HashSet<u32>,
        inferred: &mut Option<Type>,
    ) -> bool {
        if parameter.kind() != SyntaxKind::Parameter
            || parameter.name().kind() != SyntaxKind::Identifier
            // A rest binding owns the complete tail, never one scalar argument.
            || !parameter.dot_dot_dot_token().is_nil()
            || !is_javascript(parameter)
        {
            return false;
        }
        let function = parameter.parent();
        if function.kind() != SyntaxKind::FunctionDeclaration || function.name().is_nil() {
            return false;
        }
        let target = self.symbol(function.name());
        let parameter_symbol = self.symbol(parameter.name());
        // Whoever invokes a callback chooses its arguments: the calls in this
        // file do not bound them.
        if target == 0 || parameter_symbol == 0 || self.js_callbacks.contains(&target) {
            return false;
        }
        if let Some(ty) = self
            .js_parameter_types
            .get(&parameter_symbol)
            .filter(|ty| **ty != Type::Dyn)
            .cloned()
        {
            if inferred
                .as_ref()
                .is_some_and(|current| *current != ty && *current != Type::Dyn)
            {
                return false;
            }
            if inferred.is_none() {
                *inferred = Some(ty);
            }
            return true;
        }
        if !seen.insert(parameter_symbol) {
            return true;
        }
        let Some(index) = receivers::parameters(function)
            .iter()
            .position(|candidate| *candidate == parameter)
        else {
            return false;
        };
        let mut found = false;
        for call in self.calls_in_file(get_source_file_of_node(function), target) {
            let arguments = call.arguments().into_iter().collect::<Vec<_>>();
            let Some(argument) = arguments.get(index).copied() else {
                if parameter.initializer().is_nil() {
                    return false;
                }
                found = true;
                continue;
            };
            if !parameter.initializer().is_nil() && self.ty(argument).ok() == Some(Type::Undefined)
            {
                found = true;
                continue;
            }
            if argument.kind() == SyntaxKind::SpreadElement {
                return false;
            }
            let Some(ty) = self.planned_argument_type(argument) else {
                return false;
            };
            if ty == Type::Dyn {
                let argument = receivers::reference_node(argument);
                if argument.kind() != SyntaxKind::Identifier {
                    // A default initializer does not restrict other supplied
                    // values. Keep an unknown expression erased rather than
                    // freezing the ABI to the initializer's inferred shape.
                    if parameter.initializer().is_nil()
                        || !parameter.type_().is_nil()
                        || self.declared(parameter.parent()).is_some()
                    {
                        return false;
                    }
                    *inferred = Some(Type::Dyn);
                    found = true;
                    continue;
                }
                let symbol = self.symbol(argument);
                if symbol == 0 {
                    return false;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if declaration.is_nil()
                    || declaration.kind() != SyntaxKind::Parameter
                    || !self.collect_late_parameter_type(declaration, seen, inferred)
                {
                    return false;
                }
            } else {
                if inferred
                    .as_ref()
                    .is_some_and(|current| *current != ty && *current != Type::Dyn)
                {
                    return false;
                }
                if inferred.is_none() {
                    *inferred = Some(ty);
                }
            }
            found = true;
        }
        found
    }

    fn plan_default_object_parameter(&mut self, node: Node) {
        if node.initializer().is_nil() {
            return;
        }
        let initial = receivers::reference_node(node.initializer());
        if !node.type_().is_nil()
            || !node.dot_dot_dot_token().is_nil()
            || node.name().kind() != SyntaxKind::Identifier
            || initial.is_nil()
            || initial.kind() != SyntaxKind::ObjectLiteralExpression
            || !initial.properties().is_empty()
        {
            return;
        }
        let function = node.parent();
        let file = get_source_file_of_node(function);
        let text = source_frontend::prelude::source_file_text(file);
        // Documentation alone is fine; explicit JSDoc input types retain the
        // checked ABI instead of being silently erased.
        let mut owners = vec![node, function];
        let mut parent = function.parent();
        while matches!(
            parent.kind(),
            SyntaxKind::VariableDeclaration
                | SyntaxKind::VariableDeclarationList
                | SyntaxKind::VariableStatement
        ) {
            owners.push(parent);
            parent = parent.parent();
        }
        let parameter_name = node.name().text().to_string();
        for owner in owners {
            let token = source_frontend::prelude::get_token_pos_of_node(owner, file, false)
                .max(owner.pos())
                .max(0) as usize;
            let Some(prefix) = text.get(owner.pos().max(0) as usize..token) else {
                return;
            };
            if prefix.contains("@type")
                || prefix.lines().any(|line| {
                    let Some((_, tail)) = line.split_once("@param") else {
                        return false;
                    };
                    let mut tail = tail.trim_start();
                    if tail.starts_with('{') {
                        let Some(end) = tail.find('}') else {
                            return true;
                        };
                        tail = tail[end + 1..].trim_start();
                    }
                    let documented = tail
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .trim_start_matches('[')
                        .trim_start_matches("...")
                        .split(['=', ']'])
                        .next()
                        .unwrap_or_default();
                    documented == parameter_name
                })
            {
                let source = self.checker.get_type_at_location(node.name());
                let symbol = self.symbol(node.name());
                if symbol != 0
                    && let Some(ty) = self.type_id(source)
                {
                    // An explicit JSDoc object contract owns this parameter's
                    // ABI. In particular its optional fields must not be
                    // replaced later by the closed shape of one supplied
                    // object literal; the empty default observes absence.
                    self.js_parameter_types.insert(symbol, ty);
                }
                return;
            }
        }
        // Select ownership before callable signatures or record layouts are
        // cached. Keep reads, aliases and private return values on that same
        // ABI instead of projecting the live object into the inferred {}.
        let source = self.checker.get_type_at_location(node.name());
        let arms = if self.checker.ty(source).flags.intersects(TypeFlags::UNION) {
            self.checker.ty(source).types().to_vec()
        } else {
            vec![source]
        };
        if arms.iter().any(|id| {
            let flags = self.checker.ty(*id).flags;
            !flags.intersects(TypeFlags::UNDEFINED)
                && (!flags.intersects(TypeFlags::OBJECT)
                    || !self.checker.get_properties_of_type(*id).is_empty()
                    || !self.checker.get_index_infos_of_type(*id).is_empty())
        }) {
            return;
        }
        let symbol = self.symbol(node.name());
        if symbol == 0 {
            return;
        }
        self.data_bindings.insert(symbol);
        self.data_types.insert(source);
        for id in arms {
            if self.checker.ty(id).flags.intersects(TypeFlags::OBJECT) {
                self.data_types.insert(id);
            }
        }
        self.data_types
            .insert(self.checker.get_type_at_location(initial));
    }

    pub(super) fn plan_parameter_abi(&mut self, files: &[Node]) {
        let mut functions = Vec::new();
        let mut calls = Vec::new();
        let mut assignments = Vec::new();
        for file in files {
            collect(*file, &mut functions, &mut calls, &mut assignments);
        }
        // JavaScript parameters are mutable local bindings even when JSDoc or
        // a declaration describes only their incoming type. Plan an owning
        // dynamic slot before signatures are cached when a later assignment
        // can install a value outside that contract.
        let mut javascript_parameters = HashMap::new();
        for function in functions
            .iter()
            .copied()
            .filter(|node| is_javascript(*node))
        {
            for parameter in receivers::parameters(function) {
                if parameter.name().kind() != SyntaxKind::Identifier
                    || !parameter.dot_dot_dot_token().is_nil()
                {
                    continue;
                }
                let symbol = self.parameter_symbol(parameter);
                if symbol != 0 {
                    javascript_parameters.insert(symbol, parameter);
                }
            }
        }
        // A JavaScript override that adds trailing parameters (`close(callback)`
        // over `Dispatcher#close()` in undici) is also reached through the base
        // method's dispatch without them, so those parameters can be undefined.
        fn class_of_heritage(lowerer: &mut Lowerer<'_>, class: Node) -> Option<Node> {
            for clause in class.heritage_clauses().nodes() {
                if clause.token() != SyntaxKind::ExtendsKeyword {
                    continue;
                }
                let expression = clause.types().nodes().into_iter().next()?.expression();
                let mut symbol = lowerer.checker.get_symbol_at_location(expression, false);
                if symbol.0 == 0 {
                    return None;
                }
                if lowerer
                    .checker
                    .sym(symbol)
                    .flags
                    .intersects(SymbolFlags::ALIAS)
                {
                    symbol = lowerer.checker.get_aliased_symbol(symbol);
                }
                let mut declaration = lowerer.checker.sym(symbol).value_declaration;
                if !declaration.is_nil() && declaration.kind() == SyntaxKind::BinaryExpression {
                    declaration = declaration.right();
                }
                if !declaration.is_nil() && declaration.kind() == SyntaxKind::VariableDeclaration {
                    declaration = primitives::primitive_source(declaration.initializer());
                }
                return (!declaration.is_nil()
                    && matches!(
                        declaration.kind(),
                        SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                    ))
                .then_some(declaration);
            }
            None
        }
        for method in functions.iter().copied().filter(|node| {
            is_javascript(*node)
                && node.kind() == SyntaxKind::MethodDeclaration
                && matches!(
                    node.parent().kind(),
                    SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                )
                && node.name().kind() == SyntaxKind::Identifier
                && !node.modifier_flags().intersects(ModifierFlags::STATIC)
        }) {
            let name = method.name().text().to_string();
            let mut class = method.parent();
            let mut base_count = None;
            for _ in 0..8 {
                let Some(base) = class_of_heritage(self, class) else {
                    break;
                };
                if let Some(base_method) = base.members().into_iter().find(|member| {
                    member.kind() == SyntaxKind::MethodDeclaration
                        && member.name().kind() == SyntaxKind::Identifier
                        && member.name().text() == name
                        && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                }) {
                    base_count = Some(receivers::parameters(base_method).len());
                    break;
                }
                class = base;
            }
            let Some(base_count) = base_count else {
                continue;
            };
            for parameter in receivers::parameters(method).into_iter().skip(base_count) {
                if parameter.name().kind() != SyntaxKind::Identifier
                    || !parameter.dot_dot_dot_token().is_nil()
                {
                    continue;
                }
                let symbol = self.parameter_symbol(parameter);
                if symbol != 0 {
                    self.data_bindings.insert(symbol);
                    self.js_parameter_types.insert(symbol, Type::Dyn);
                }
            }
        }
        for assignment in &assignments {
            let symbol = self.symbol(assignment.left());
            let Some(parameter) = javascript_parameters.get(&symbol).copied() else {
                continue;
            };
            let checked = self.checker.get_type_at_location(parameter);
            let Some(expected) = self.type_id(checked) else {
                continue;
            };
            if expected == Type::Dyn {
                // Optional-argument shuffling in untyped JavaScript
                // (`if (typeof env === 'function') { cb = env; env =
                // undefined }` in ssh2's client): the call-site
                // specialization would freeze the slot to one argument kind.
                let value = receivers::reference_node(assignment.right());
                let shuffled = matches!(
                    value.kind(),
                    SyntaxKind::NullKeyword | SyntaxKind::VoidExpression
                ) || (value.kind() == SyntaxKind::Identifier
                    && value.text() == "undefined")
                    || (value.kind() == SyntaxKind::Identifier
                        && javascript_parameters
                            .get(&self.symbol(value))
                            .is_some_and(|other| other.parent() == parameter.parent()));
                if shuffled {
                    self.data_bindings.insert(symbol);
                    self.js_parameter_types.insert(symbol, Type::Dyn);
                }
                continue;
            }
            let actual = self
                .planned_argument_type(assignment.right())
                .or_else(|| self.ty(assignment.right()).ok());
            if actual.as_ref().is_some_and(|actual| {
                *actual == Type::Dyn || !self.contextual_result_compatible(actual, &expected)
            }) {
                self.data_bindings.insert(symbol);
                self.js_parameter_types.insert(symbol, Type::Dyn);
            }
        }
        // `class NodeError extends Base` with `Base` a JavaScript parameter:
        // the parameter carries constructor values chosen per call (Error,
        // TypeError), so it owns a dynamic slot rather than a callable view.
        fn heritage_identifiers(node: Node, found: &mut Vec<Node>) {
            if matches!(
                node.kind(),
                SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
            ) {
                for clause in node.heritage_clauses().nodes() {
                    if clause.token() != SyntaxKind::ExtendsKeyword {
                        continue;
                    }
                    for ty in clause.types().nodes() {
                        if ty.expression().kind() == SyntaxKind::Identifier {
                            found.push(ty.expression());
                        }
                    }
                }
            }
            node.for_each_child(&mut |child| {
                heritage_identifiers(child, found);
                false
            });
        }
        // `Reader.prototype.readByte = function (peek) { ... }` with
        // `@param {Boolean} peek`: a function expression stored into a
        // property is called through erased receivers with any number of
        // arguments, so a scalar JSDoc parameter can still be undefined.
        for function in functions
            .iter()
            .copied()
            .filter(|node| is_javascript(*node) && node.kind() == SyntaxKind::FunctionExpression)
        {
            let mut owner = function.parent();
            while owner.kind() == SyntaxKind::ParenthesizedExpression {
                owner = owner.parent();
            }
            let stored = owner.kind() == SyntaxKind::BinaryExpression
                && owner.operator_token().kind() == SyntaxKind::EqualsToken
                && matches!(
                    owner.left().kind(),
                    SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
                );
            if !stored {
                continue;
            }
            for parameter in receivers::parameters(function) {
                if parameter.name().kind() != SyntaxKind::Identifier
                    || !parameter.dot_dot_dot_token().is_nil()
                    || !parameter.initializer().is_nil()
                {
                    continue;
                }
                let checked = self.checker.get_type_at_location(parameter);
                if matches!(
                    self.type_id(checked),
                    Some(Type::F64 | Type::String | Type::Bool)
                ) {
                    let symbol = self.parameter_symbol(parameter);
                    if symbol != 0 {
                        self.data_bindings.insert(symbol);
                        self.js_parameter_types.insert(symbol, Type::Dyn);
                    }
                }
            }
        }
        let mut heritage = Vec::new();
        for function in functions
            .iter()
            .copied()
            .filter(|node| is_javascript(*node))
        {
            if !function.body().is_nil() {
                heritage_identifiers(function.body(), &mut heritage);
            }
        }
        for identifier in heritage {
            let symbol = self.symbol(identifier);
            if javascript_parameters.contains_key(&symbol) {
                self.data_bindings.insert(symbol);
                self.js_parameter_types.insert(symbol, Type::Dyn);
            }
        }
        let mut targets = HashMap::new();
        let mut parameter_owners = HashMap::new();
        let mut return_edges = Vec::new();
        for function in functions.iter().copied() {
            let javascript = is_javascript(function);
            let declared = self.declared(function).is_some();
            let declared_generator_iterable = javascript
                && self.declared(function).is_some_and(|hint| {
                    hint.params
                        .iter()
                        .flatten()
                        .any(|ty| matches!(ty, Type::Generator { r#async: false, .. }))
                });
            let declared_erased_parameter = javascript
                && self
                    .declared(function)
                    .is_some_and(|hint| hint.params.iter().flatten().any(|ty| *ty == Type::Dyn));
            if (!javascript
                && !matches!(
                    function.kind(),
                    SyntaxKind::FunctionDeclaration | SyntaxKind::Constructor
                ))
                || (function.kind() != SyntaxKind::Constructor
                    && declared
                    && !declared_generator_iterable
                    && !declared_erased_parameter)
            {
                continue;
            }
            if function.kind() == SyntaxKind::MethodDeclaration
                && (function.parent().kind() != SyntaxKind::ClassDeclaration
                    || function.modifier_flags().intersects(ModifierFlags::STATIC)
                    || function.name().kind() != SyntaxKind::Identifier)
            {
                continue;
            }
            if function.parent().kind() == SyntaxKind::VariableDeclaration
                && self.declared(function.parent()).is_some()
            {
                continue;
            }
            if javascript {
                for param in receivers::parameters(function) {
                    self.plan_default_object_parameter(param);
                }
            }
            let binding = if function.kind() == SyntaxKind::Constructor {
                let class = function.parent();
                if !matches!(
                    class.kind(),
                    SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                ) {
                    continue;
                }
                if !class.name().is_nil() {
                    class.name()
                } else if class.parent().kind() == SyntaxKind::VariableDeclaration {
                    class.parent().name()
                } else {
                    continue;
                }
            } else if matches!(
                function.kind(),
                SyntaxKind::FunctionDeclaration | SyntaxKind::MethodDeclaration
            ) {
                function.name()
            } else if function.parent().kind() == SyntaxKind::VariableDeclaration {
                let declaration = function.parent();
                if self.declared(declaration).is_some() {
                    continue;
                }
                declaration.name()
            } else {
                continue;
            };
            if binding.is_nil() || binding.kind() != SyntaxKind::Identifier {
                continue;
            }
            let symbol = self.symbol(binding);
            if symbol != 0 {
                let params = receivers::parameters(function);
                for param in &params {
                    if param.name().kind() == SyntaxKind::Identifier {
                        parameter_owners.insert(self.symbol(param.name()), symbol);
                    }
                }
                targets.insert(symbol, params);
                if function.kind() == SyntaxKind::FunctionDeclaration && !function.body().is_nil() {
                    // Unannotated JavaScript inference can collapse a private
                    // scalar success path to its concrete arm even though an
                    // early `return undefined` remains observable. Feed JS
                    // declarations into the same monotone absence analysis as
                    // TS declarations so the function ABI is widened before
                    // any caller or body is lowered.
                    let mut returns = Vec::new();
                    collect_returns(function.body(), &mut returns);
                    return_edges.extend(returns.into_iter().map(|value| (symbol, value)));
                }
            }
        }
        let target_symbols = targets.keys().copied().collect::<HashSet<_>>();
        let mut escaping = HashSet::new();
        for file in files {
            self.collect_escaping_private_functions(*file, &target_symbols, &mut escaping);
        }
        let mut direct_calls = HashMap::<u32, Vec<Vec<Node>>>::new();
        for call in calls.iter().copied() {
            let target = self.call_target(call.expression(), &mut HashSet::new());
            if target != 0 {
                direct_calls
                    .entry(target)
                    .or_default()
                    .push(call.arguments().into_iter().collect());
            }
        }
        let mut edges = Vec::new();
        for call in calls.iter().copied() {
            let target = self.call_target(call.expression(), &mut HashSet::new());
            let Some(params) = targets.get(&target) else {
                continue;
            };
            let arguments: Vec<_> = call.arguments().into_iter().collect();
            // A spread has no fixed source slots in this frontend contract.
            if arguments
                .iter()
                .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
            {
                continue;
            }
            for (index, param) in params.iter().copied().enumerate() {
                if param.name().kind() != SyntaxKind::Identifier
                    || !param.dot_dot_dot_token().is_nil()
                {
                    continue;
                }
                let symbol = self.symbol(param.name());
                edges.push((symbol, arguments.get(index).copied()));
            }
        }
        // JavaScript and JSDoc declarations are descriptive, not an invariant
        // boundary: packages routinely call their own helpers with values
        // outside the published annotation. Meet every direct call site before
        // lowering the implementation so those slots retain the owning dynamic
        // representation instead of coercing unrelated scalars into a union.
        for function in functions
            .iter()
            .copied()
            .filter(|function| is_javascript(*function))
        {
            let binding = if function.kind() == SyntaxKind::Constructor {
                let class = function.parent();
                if matches!(
                    class.kind(),
                    SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                ) && !class.name().is_nil()
                {
                    class.name()
                } else if class.parent().kind() == SyntaxKind::VariableDeclaration {
                    class.parent().name()
                } else {
                    Node::NIL
                }
            } else if matches!(
                function.kind(),
                SyntaxKind::FunctionDeclaration | SyntaxKind::MethodDeclaration
            ) {
                function.name()
            } else if function.parent().kind() == SyntaxKind::VariableDeclaration {
                function.parent().name()
            } else {
                Node::NIL
            };
            if binding.is_nil() || binding.kind() != SyntaxKind::Identifier {
                continue;
            }
            let target = self.symbol(binding);
            if target == 0 {
                continue;
            }
            let params = receivers::parameters(function);
            let Some(call_sets) = direct_calls.get(&target) else {
                continue;
            };
            for arguments in call_sets {
                // `new BodyReadable({ contentLength: ok ? Number(n) : null })`
                // against JSDoc `[opts.contentLength]` {number} (undici): the
                // options pattern keeps the caller's dynamic object.
                for (index, parameter) in params.iter().copied().enumerate() {
                    if parameter.name().kind() != SyntaxKind::ObjectBindingPattern
                        || self.js_dynamic_patterns.contains(&parameter)
                    {
                        continue;
                    }
                    let Some(argument) = arguments.get(index).copied() else {
                        continue;
                    };
                    let literal = receivers::reference_node(argument);
                    if literal.kind() != SyntaxKind::ObjectLiteralExpression {
                        continue;
                    }
                    let checked = self.checker.get_type_at_location(parameter);
                    let Some(Type::Record { shape_id }) = self.type_id(checked) else {
                        continue;
                    };
                    let contradicted = literal.properties().into_iter().any(|property| {
                        property.kind() == SyntaxKind::PropertyAssignment
                            && may_be_null(property.initializer())
                            && self
                                .data_property_name(property.name())
                                .and_then(|name| {
                                    self.records[shape_id]
                                        .fields
                                        .iter()
                                        .find(|field| field.name == name)
                                        .map(|field| field.r#type.clone())
                                })
                                .is_some_and(|field| match field {
                                    Type::Null | Type::Dyn => false,
                                    Type::Union { union_id } => {
                                        !self.unions[union_id].arms.contains(&Type::Null)
                                    }
                                    _ => true,
                                })
                    });
                    if contradicted {
                        self.js_dynamic_patterns.insert(parameter);
                    }
                }
                for (index, parameter) in params.iter().copied().enumerate() {
                    if parameter.name().kind() != SyntaxKind::Identifier
                        || !parameter.dot_dot_dot_token().is_nil()
                    {
                        continue;
                    }
                    let Some(argument) = arguments.get(index).copied() else {
                        continue;
                    };
                    let checked = self.checker.get_type_at_location(parameter);
                    // Use the paired declaration when its indexed-object
                    // union needs the owning-argument check below. Inferred
                    // `any` would otherwise hide the incompatible layout
                    // until after that declaration-based ABI was fixed.
                    let Some(expected) = self
                        .declared(function)
                        .and_then(|hint| hint.params.get(index).cloned().flatten())
                        .filter(|ty| {
                            matches!(ty, Type::Union { union_id }
                            if self.unions[*union_id].arms.iter().any(|arm|
                                matches!(arm, Type::Record { shape_id }
                                    if self.records[*shape_id].index_value.is_some())))
                        })
                        .or_else(|| self.type_id(checked))
                    else {
                        continue;
                    };
                    let actual = self
                        .planned_argument_type(argument)
                        .or_else(|| self.ty(argument).ok());
                    if actual.as_ref().is_some_and(|actual| {
                        let callback_width_mismatch = matches!(
                            (actual, &expected),
                            (
                                Type::Func {
                                    params: actual,
                                    rest: false,
                                    ..
                                },
                                Type::Func {
                                    params: expected,
                                    rest: false,
                                    ..
                                }
                            ) if actual.len() > expected.len()
                        );
                        // A declared JSON-like union can contain an indexed
                        // object arm, while a caller owns a closed record.
                        // The dynamic record cannot be checked as that union
                        // just by accepting its structural annotation: the
                        // union's tagged object arm has a different layout.
                        // Keep the JavaScript parameter's owning value instead.
                        let indexed_object_union =
                            matches!(actual, Type::Record { .. } | Type::Dyn)
                                && matches!(&expected, Type::Union { union_id }
                                if self.unions[*union_id].arms.iter().any(|arm|
                                    matches!(arm, Type::Record { shape_id }
                                        if self.records[*shape_id].index_value.is_some())));
                        let js_coercion = matches!(actual, Type::Dyn | Type::Bool)
                            && expected == Type::String
                            && parameter.initializer().is_nil()
                            && {
                                let id = self.parameter_symbol(parameter);
                                id != 0 && self.parameter_needs_js_coercion(function.body(), id)
                            };
                        callback_width_mismatch || js_coercion
                            || indexed_object_union
                            // A dynamic options argument can still be absent.
                            // Projecting it to a JSDoc dictionary on entry
                            // prevents the callee from applying its defaults.
                            || (matches!(actual, Type::Dyn)
                                && matches!(&expected, Type::Record { shape_id }
                                    if self.records[*shape_id].index_value.is_some()))
                            || !self.contextual_result_compatible(actual, &expected)
                    }) {
                        let symbol = self.parameter_symbol(parameter);
                        if symbol != 0 {
                            self.js_parameter_types.insert(symbol, Type::Dyn);
                        }
                    }
                }
            }
        }
        // The same contradiction through an alias the direct-call map cannot
        // name (`const { Readable } = require('./readable')`, re-exported as
        // `{ Readable: BodyReadable }` in undici): resolve the call's signature.
        for call in calls.iter().copied().filter(|call| is_javascript(*call)) {
            let arguments = call.arguments().into_iter().collect::<Vec<_>>();
            let candidates = arguments
                .iter()
                .enumerate()
                .filter(|(_, argument)| {
                    let literal = receivers::reference_node(**argument);
                    literal.kind() == SyntaxKind::ObjectLiteralExpression
                        && literal.properties().into_iter().any(|property| {
                            property.kind() == SyntaxKind::PropertyAssignment
                                && may_be_null(property.initializer())
                        })
                })
                .map(|(index, argument)| (index, receivers::reference_node(*argument)))
                .collect::<Vec<_>>();
            // Object-valued arguments into JSDoc-typed identifier parameters
            // (`#setupDecompressorEvents(decompressor, controller)` with
            // `@param {DecompressorStream}` in undici, given a native
            // Transform): the descriptive annotation must not refuse them.
            let object_arguments = arguments
                .iter()
                .enumerate()
                .filter_map(|(index, argument)| {
                    if argument.kind() == SyntaxKind::SpreadElement {
                        return None;
                    }
                    let actual = self.planned_argument_type(*argument)?;
                    matches!(actual, Type::Object { .. } | Type::Record { .. })
                        .then_some((index, actual))
                })
                .collect::<Vec<_>>();
            // `this.#queryCache(request, options)` (undici's Cache) and
            // `SmartBuffer.fromBuffer(data)` (socks; smart-buffer's static
            // `fromBuffer(buff, encoding)`) omit a trailing parameter; the
            // direct-call map cannot name member callees, so their absence is
            // planned from the resolved JavaScript method signature.
            let private_callee = call.expression().kind() == SyntaxKind::PropertyAccessExpression;
            if candidates.is_empty() && object_arguments.is_empty() && !private_callee {
                continue;
            }
            let signature = self.checker.get_resolved_signature_exported(call);
            if signature.0 == 0 {
                continue;
            }
            let declaration = self.checker.sig(signature).declaration;
            if declaration.is_nil() || !is_javascript(declaration) {
                continue;
            }
            let params = receivers::parameters(declaration);
            // An object can also expose an arrow or ordinary function
            // through shorthand properties. Missing parameters there are
            // just as observable as on a method declaration.
            if private_callee
                && matches!(
                    declaration.kind(),
                    SyntaxKind::MethodDeclaration
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::FunctionDeclaration
                )
                && !arguments
                    .iter()
                    .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
            {
                for parameter in params.iter().skip(arguments.len()) {
                    if parameter.name().kind() != SyntaxKind::Identifier
                        || !parameter.dot_dot_dot_token().is_nil()
                        || !parameter.question_token().is_nil()
                        || !parameter.initializer().is_nil()
                    {
                        continue;
                    }
                    let symbol = self.parameter_symbol(*parameter);
                    if symbol != 0 {
                        self.js_absence_parameters.insert(symbol);
                    }
                }
            }
            for (index, actual) in object_arguments {
                let Some(parameter) = params.get(index).copied() else {
                    continue;
                };
                if parameter.name().kind() != SyntaxKind::Identifier
                    || !parameter.dot_dot_dot_token().is_nil()
                {
                    continue;
                }
                let symbol = self.parameter_symbol(parameter);
                if symbol == 0 || self.js_parameter_types.get(&symbol) == Some(&Type::Dyn) {
                    continue;
                }
                let checked = self.checker.get_type_at_location(parameter);
                let Some(expected) = self.type_id(checked) else {
                    continue;
                };
                if expected != Type::Dyn && !self.contextual_result_compatible(&actual, &expected) {
                    self.js_parameter_types.insert(symbol, Type::Dyn);
                }
            }
            for (index, literal) in candidates {
                let Some(parameter) = params.get(index).copied() else {
                    continue;
                };
                if parameter.name().kind() != SyntaxKind::ObjectBindingPattern
                    || self.js_dynamic_patterns.contains(&parameter)
                {
                    continue;
                }
                let checked = self.checker.get_type_at_location(parameter);
                let Some(Type::Record { shape_id }) = self.type_id(checked) else {
                    continue;
                };
                let contradicted = literal.properties().into_iter().any(|property| {
                    property.kind() == SyntaxKind::PropertyAssignment
                        && may_be_null(property.initializer())
                        && self
                            .data_property_name(property.name())
                            .and_then(|name| {
                                self.records[shape_id]
                                    .fields
                                    .iter()
                                    .find(|field| field.name == name)
                                    .map(|field| field.r#type.clone())
                            })
                            .is_some_and(|field| match field {
                                Type::Null | Type::Dyn => false,
                                Type::Union { union_id } => {
                                    !self.unions[union_id].arms.contains(&Type::Null)
                                }
                                _ => true,
                            })
                });
                if contradicted {
                    self.js_dynamic_patterns.insert(parameter);
                }
            }
        }
        // TypeScript declarations also erase at runtime. A JSON-like indexed
        // union cannot safely adopt a caller's concrete record by merely
        // checking its tag; preserve the record owner at every direct call.
        // The body's normal typed operations still have to validate their
        // actual inputs, and the function keeps its declared result ABI.
        let mut asserted_binding_parameters = HashSet::new();
        for function in functions.iter().copied().filter(|function| {
            !is_javascript(*function)
                && function.kind() == SyntaxKind::FunctionDeclaration
                && !function.name().is_nil()
                && !function.body().is_nil()
        }) {
            let target = self.symbol(function.name());
            let Some(call_sets) = direct_calls.get(&target) else {
                continue;
            };
            for (index, parameter) in receivers::parameters(function).into_iter().enumerate() {
                if parameter.name().kind() != SyntaxKind::Identifier
                    || !parameter.dot_dot_dot_token().is_nil()
                {
                    continue;
                }
                if !escaping.contains(&target)
                    && matches!(
                        self.ty(parameter.name()),
                        Ok(Type::F64 | Type::String | Type::Bool | Type::Bigint | Type::Symbol)
                    )
                    && call_sets.iter().any(|arguments| {
                        arguments
                            .get(index)
                            .is_some_and(|argument| self.asserted_array_binding_argument(*argument))
                    })
                {
                    // Array destructuring can yield undefined even when the
                    // checker infers a scalar and the source asserts `!`.
                    let symbol = self.parameter_symbol(parameter);
                    if symbol != 0 {
                        self.js_parameter_types.insert(symbol, Type::Dyn);
                        asserted_binding_parameters.insert(symbol);
                    }
                    continue;
                }
                let checked = self.checker.get_type_at_location(parameter);
                // Imported aliases can give the parameter node an `any`
                // checker view while its identifier retains the declared
                // union used by signature construction.
                let name_type = self.ty(parameter.name()).ok();
                let planned_type = name_type
                    .filter(|ty| matches!(ty, Type::Union { .. }))
                    .or_else(|| self.type_id(checked));
                let Some(Type::Union { union_id }) = planned_type else {
                    continue;
                };
                if !self.unions[union_id].arms.iter().any(|arm| {
                    matches!(arm, Type::Record { shape_id }
                        if self.records[*shape_id].index_value.is_some())
                }) {
                    continue;
                }
                let requires_owner = call_sets.iter().any(|arguments| {
                    arguments.get(index).is_some_and(|argument| {
                        self.planned_argument_type(*argument)
                            .or_else(|| self.ty(*argument).ok())
                            .is_some_and(|ty| matches!(ty, Type::Record { .. } | Type::Dyn))
                    })
                });
                if requires_owner {
                    let symbol = self.parameter_symbol(parameter);
                    if symbol != 0 {
                        self.js_parameter_types.insert(symbol, Type::Dyn);
                    }
                }
            }
        }
        // JSON.stringify and an asserted indexed read can return undefined.
        // Direct forwarding functions retain that owning result even when
        // their declarations advertise a narrower scalar.
        let mut owning_return_edges = Vec::new();
        let mut owning_value_functions = HashSet::new();
        for function in functions.iter().copied().filter(|function| {
            function.kind() == SyntaxKind::FunctionDeclaration
                && !function.name().is_nil()
                && !function.body().is_nil()
                && function.asterisk_token().is_nil()
        }) {
            let symbol = self.symbol(function.name());
            if symbol == 0 {
                continue;
            }
            let dynamic_parameter = receivers::parameters(function)
                .into_iter()
                .any(|parameter| {
                    let id = self.parameter_symbol(parameter);
                    self.js_parameter_types.get(&id) == Some(&Type::Dyn)
                });
            let mut returned = Vec::new();
            collect_returns(function.body(), &mut returned);
            for value in returned.into_iter().filter(|value| !value.is_nil()) {
                if (dynamic_parameter && self.json_stringify_result(value))
                    || self.array_asserted_live_element(value)
                {
                    owning_value_functions.insert(symbol);
                }
                let value = primitives::primitive_source(value);
                // A function can own ordinary mutable lookup tables. An
                // inferred scalar result (including a JSDoc annotation) is
                // not a runtime guarantee for table[key]. Preserve the JS
                // value across the return and direct forwarding edges.
                if value.kind() == SyntaxKind::ElementAccessExpression
                    && is_javascript(function)
                    && self
                        .literal_property_key(value.argument_expression())
                        .is_none()
                {
                    let table = primitives::primitive_source(value.expression());
                    if table.kind() == SyntaxKind::PropertyAccessExpression
                        && table.expression().kind() == SyntaxKind::Identifier
                    {
                        let owner = self.symbol(table.expression());
                        if owner != 0 {
                            let declaration = self.checker.sym(SymbolId(owner)).value_declaration;
                            if !declaration.is_nil()
                                && declaration.kind() == SyntaxKind::FunctionDeclaration
                            {
                                owning_value_functions.insert(symbol);
                            }
                        }
                    }
                }
                if value.kind() == SyntaxKind::CallExpression {
                    let callee = self.call_target(value.expression(), &mut HashSet::new());
                    if callee != 0 {
                        owning_return_edges.push((symbol, callee));
                    }
                }
            }
        }
        loop {
            let mut changed = false;
            for (caller, callee) in &owning_return_edges {
                if owning_value_functions.contains(callee) {
                    changed |= owning_value_functions.insert(*caller);
                }
            }
            if !changed {
                break;
            }
        }
        self.nominal_return_functions.extend(owning_value_functions);
        // A structural interface parameter may receive a concrete class at a
        // `new` boundary.  A class instance cannot be copied into the record
        // payload used by an optional interface union: doing so loses its
        // nominal identity, methods, accessors and mutations.  Select the
        // owning NativeValue ABI before constructor signatures and class
        // fields are cached.  Repeat so a derived constructor forwarding its
        // parameter through `super(...)` carries the same decision into the
        // base constructor.
        // Published JavaScript declarations and JSDoc can describe a narrower
        // result than the implementation really returns. This is an ordinary
        // function ABI decision and must not depend on whether the nominal
        // class inventory happened to be ready for this planning pass.
        for function in functions.iter().copied() {
            if function.body().is_nil()
                || function.name().is_nil()
                || !parameter_abi::is_javascript(function)
                || !function.asterisk_token().is_nil()
            {
                continue;
            }
            let signature = self.checker.get_signature_from_declaration(function);
            let checked_result = self.checker.get_return_type_of_signature(signature);
            // `get_return_type_of_signature` sees the JavaScript
            // implementation signature. A paired declaration or inherited
            // public contract can be narrower and is the ABI that
            // `function_signature` will actually publish, so compare against
            // that same contract here.
            let expected = self
                .declared(function)
                .and_then(|hint| hint.ret.clone())
                .or_else(|| self.type_id(checked_result));
            let Some(expected) = expected else {
                continue;
            };
            let mut returns = Vec::new();
            collect_returns(function.body(), &mut returns);
            let implementation_result =
                if function.modifier_flags().intersects(ModifierFlags::ASYNC) {
                    match &expected {
                        Type::Promise { inner } => inner.as_ref(),
                        _ => &expected,
                    }
                } else {
                    &expected
                };
            let returns_incompatible = returns.iter().copied().any(|expression| {
                if expression.is_nil() {
                    return false;
                }
                let checked = self.checker.get_type_at_location(expression);
                self.type_id(checked).is_some_and(|actual| {
                    // A JS factory may advertise an instance while returning a
                    // function with copied properties. A dynamic result can
                    // cross a contextual call boundary, but that does not
                    // prove the nominal layout required for instance storage.
                    (matches!(implementation_result, Type::Object { .. })
                        && matches!(actual, Type::Dyn | Type::Func { .. }))
                        || !self.contextual_result_compatible(&actual, implementation_result)
                })
            });
            if std::env::var_os("JS_RUST_TRACE_RETURN_ABI").is_some() {
                let actual = returns
                    .iter()
                    .copied()
                    .filter(|expression| !expression.is_nil())
                    .filter_map(|expression| {
                        let checked = self.checker.get_type_at_location(expression);
                        self.type_id(checked)
                    })
                    .collect::<Vec<_>>();
                eprintln!(
                    "js-rust: return-abi name={} symbol={} expected={expected:?} implementation={implementation_result:?} actual={actual:?} incompatible={returns_incompatible}",
                    function.name().text(),
                    self.symbol(function.name()),
                );
            }
            if returns_incompatible || self.returns_rebound_collection(function) {
                let symbol = self.symbol(function.name());
                if symbol != 0 {
                    self.nominal_return_functions.insert(symbol);
                }
            }
        }
        if self.class_inventory_ready() {
            // Determine which slots have a structural contract before any
            // call edge marks that contract as dynamic. Two different
            // helpers can take the same interface. Planning the first one
            // must not hide the second one's parameter from this pass.
            let mut structural_edges = Vec::new();
            for (symbol, argument) in &edges {
                let declaration = self.checker.sym(SymbolId(*symbol)).value_declaration;
                if declaration.is_nil() || declaration.kind() != SyntaxKind::Parameter {
                    continue;
                }
                let checked = self.checker.get_type_at_location(declaration);
                if let Some(expected) = self.type_id(checked)
                    && self.structural_record_parameter_abi(&expected)
                {
                    structural_edges.push((*symbol, *argument, checked));
                }
            }
            loop {
                let mut changed = false;
                for (symbol, argument, checked) in &structural_edges {
                    let nominal = if let Some(argument) = argument {
                        let reference = receivers::reference_node(*argument);
                        let source_symbol = if reference.kind() == SyntaxKind::Identifier {
                            self.symbol(reference)
                        } else {
                            0
                        };
                        let checked_source = self.checker.get_type_at_location(reference);
                        matches!(self.type_id(checked_source), Some(Type::Object { .. }))
                            || self.instance_this_argument(reference)
                            || source_symbol != 0 && self.data_bindings.contains(&source_symbol)
                    } else {
                        false
                    };
                    if nominal {
                        changed |= self.data_bindings.insert(*symbol);
                        self.data_types.insert(*checked);
                    }
                }
                if !changed {
                    break;
                }
            }
            for function in functions.iter().copied() {
                if function.body().is_nil() || function.name().is_nil() {
                    continue;
                }
                let signature = self.checker.get_signature_from_declaration(function);
                let checked_result = self.checker.get_return_type_of_signature(signature);
                let Some(expected) = self.type_id(checked_result) else {
                    continue;
                };
                let mut returns = Vec::new();
                collect_returns(function.body(), &mut returns);
                if !self.structural_record_result_abi(&expected) {
                    continue;
                }
                let returns_nominal = returns.iter().copied().any(|expression| {
                    if expression.is_nil() {
                        return false;
                    }
                    let checked = self.checker.get_type_at_location(expression);
                    self.type_id(checked)
                        .is_some_and(|actual| self.nominal_object_result_abi(&actual))
                });
                if returns_nominal {
                    let symbol = self.symbol(function.name());
                    if symbol != 0 {
                        self.nominal_return_functions.insert(symbol);
                    }
                    let owning_view = if matches!(expected, Type::Promise { .. }) {
                        self.generic_arguments(checked_result).first().copied()
                    } else {
                        Some(checked_result)
                    };
                    if let Some(owning_view) = owning_view {
                        self.data_types.insert(owning_view);
                        let names = self
                            .checker
                            .get_properties_of_type(owning_view)
                            .iter()
                            .map(|property| self.checker.sym(*property).name.to_string())
                            .collect();
                        self.classes.defer_interface_methods(owning_view, names);
                    }
                }
            }
        }
        // A private function whose identity never escapes is a closed-world
        // callable. If every direct call supplies the same represented type,
        // use that type for an otherwise-erased JavaScript parameter. Repeat
        // to propagate contracts through private function-to-function calls.
        // A concrete choice can affect the next parameter's inferred type.
        // Walk the same first-call order on every pass and across processes.
        // Group once, since only the inferred types change between passes.
        let mut candidates = Vec::<(u32, Vec<Option<Node>>)>::new();
        let mut positions = HashMap::new();
        for &(symbol, argument) in &edges {
            let index = *positions.entry(symbol).or_insert_with(|| {
                candidates.push((symbol, Vec::new()));
                candidates.len() - 1
            });
            candidates[index].1.push(argument);
        }
        drop(positions);
        loop {
            let mut changed = false;
            for &(symbol, ref arguments) in &candidates {
                let Some(owner) = parameter_owners.get(&symbol) else {
                    continue;
                };
                if asserted_binding_parameters.contains(&symbol) {
                    continue;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                let function = declaration.parent();
                let parameter_index = receivers::parameters(function)
                    .iter()
                    .position(|candidate| *candidate == declaration);
                let published_erased = parameter_index.is_some_and(|index| {
                    self.declared(function)
                        .and_then(|hint| hint.params.get(index))
                        .and_then(|ty| ty.as_ref())
                        == Some(&Type::Dyn)
                });
                let parametric_callback = parameter_index.is_some_and(|index| {
                    self.declared(function)
                        .and_then(|hint| hint.parametric_callback_results.get(index))
                        .copied()
                        .unwrap_or(false)
                });
                // A record-only set of calls does not change the meaning of
                // an explicit unknown parameter. The implementation may test
                // typeof and read the same parameter as a primitive.
                fn guards_parameter(lowerer: &mut Lowerer<'_>, node: Node, symbol: u32) -> bool {
                    if node.is_nil() {
                        return false;
                    }
                    if node.kind() == SyntaxKind::TypeOfExpression {
                        let operand = receivers::reference_node(node.expression());
                        return operand.kind() == SyntaxKind::Identifier
                            && lowerer.symbol(operand) == symbol;
                    }
                    let mut found = false;
                    node.for_each_child(&mut |child| {
                        found = guards_parameter(lowerer, child, symbol);
                        found
                    });
                    found
                }
                let guarded_unknown = declaration.kind() == SyntaxKind::Parameter
                    && !declaration.type_().is_nil()
                    && declaration.type_().kind() == SyntaxKind::UnknownKeyword
                    && guards_parameter(self, function.body(), symbol);
                if published_erased || parametric_callback || guarded_unknown {
                    // A published erased slot has one JavaScript implementation
                    // for every admitted value. In particular, `getter: () =>
                    // T` must retain its function object as an owning value.
                    // Specializing either contract from the first call splits
                    // later aliases/reexports and corrupts the public ABI.
                    if self.js_parameter_types.get(&symbol) != Some(&Type::Dyn) {
                        self.js_parameter_types.insert(symbol, Type::Dyn);
                        changed = true;
                    }
                    continue;
                }
                // A pre-inventory pass may only be able to prove Dyn for a
                // `new SourceClass()` value in emitted JavaScript. Preserve
                // every concrete decision, but allow the post-class-inventory
                // pass to monotonically refine that erased placeholder.
                let generator_refinement = self
                    .js_parameter_types
                    .get(&symbol)
                    .is_some_and(|ty| matches!(ty, Type::Generator { .. }));
                if self
                    .js_parameter_types
                    .get(&symbol)
                    .is_some_and(|ty| *ty != Type::Dyn)
                    && !generator_refinement
                {
                    continue;
                }
                let mut inferred = None;
                let mut valid = true;
                for &argument in arguments {
                    let Some(argument) = argument else {
                        continue;
                    };
                    let planned = self.planned_argument_type(argument);
                    let Some(ty) = planned else {
                        valid = false;
                        break;
                    };
                    if inferred.as_ref().is_some_and(|current| *current != ty) {
                        valid = false;
                        break;
                    }
                    inferred = Some(ty);
                }
                let source = self.checker.get_type_at_location(declaration);
                let erased = self
                    .checker
                    .ty(source)
                    .flags
                    .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN);
                let published_generator = parameter_index.is_some_and(|index| {
                    self.declared(function)
                        .and_then(|hint| hint.params.get(index))
                        .and_then(|ty| ty.as_ref())
                        .is_some_and(|ty| matches!(ty, Type::Generator { r#async: false, .. }))
                });
                let paired_erased_generator = erased
                    && escaping.contains(owner)
                    && self.declared(function).is_some()
                    && inferred
                        .as_ref()
                        .is_some_and(|ty| matches!(ty, Type::Generator { .. }));
                let expected_iterable = self.type_id(source);
                let synchronous_iterable = inferred.clone().and_then(|ty| {
                    expected_iterable
                        .as_ref()
                        .and_then(|expected| self.synchronous_iterable_argument(ty, expected))
                });
                let generator_iterable = synchronous_iterable.is_some()
                    && (self.standard_iterator_type(source) || erased);
                let generator_union = inferred.clone().filter(|ty| {
                    matches!(ty, Type::Union { .. })
                        && self.synchronous_generator_argument(ty.clone()).is_some()
                });
                let escaping_erased_generator = erased
                    && escaping.contains(owner)
                    && generator_union.is_some()
                    && !published_generator;
                let published_generator_union = published_generator && generator_union.is_some();
                let selected = if escaping_erased_generator && !paired_erased_generator {
                    Some(Type::Dyn)
                } else {
                    generator_union
                        .clone()
                        .or_else(|| synchronous_iterable.clone())
                        .or_else(|| inferred.clone())
                };
                let trace_filter = std::env::var("JS_RUST_TRACE_PARAMETER_ABI").ok();
                let trace_owner = declaration.parent();
                let trace_name = if trace_owner.name().is_nil() {
                    ""
                } else {
                    trace_owner.name().text()
                };
                if trace_filter.as_deref().is_some_and(|filter| {
                    filter.is_empty()
                        || filter == "all"
                        || trace_name.contains(filter)
                        || (filter == "legacy"
                            && (generator_refinement
                                || generator_union.is_some()
                                || declaration.parent().kind() == SyntaxKind::MethodDeclaration))
                }) {
                    eprintln!(
                        "js-rust: parameter ABI owner={} param={} existing={:?} inferred={inferred:?} expected={expected_iterable:?} selected={:?} valid={valid} escaping={}",
                        trace_name,
                        declaration.name().text(),
                        self.js_parameter_types.get(&symbol),
                        selected,
                        escaping.contains(owner),
                    );
                }
                let child_borrow = valid
                    && !escaping.contains(owner)
                    && inferred.as_ref() == Some(&Type::Child)
                    && expected_iterable.as_ref().is_some_and(|ty| {
                        let Type::Record { shape_id } = ty else {
                            return false;
                        };
                        let record = &self.records[*shape_id];
                        !record.tuple
                            && record.fields.len() == 2
                            && record
                                .fields
                                .iter()
                                .any(|field| field.name == "pid" && field.r#type == Type::F64)
                            && record.fields.iter().any(|field| {
                                field.name == "kill"
                                    && matches!(&field.r#type, Type::Func { params, ret, .. }
                                        if params.len() == 1 && **ret == Type::Void)
                            })
                    });
                // Public JavaScript methods can also be invoked through an
                // erased receiver. The observed calls are not a closed set:
                // propagating one concrete class down a forwarding chain
                // would reject another class at a downstream constructor.
                if erased
                    && is_javascript(function)
                    && function.kind() == SyntaxKind::MethodDeclaration
                    && !function.modifier_flags().intersects(ModifierFlags::PRIVATE)
                    && function.name().kind() == SyntaxKind::Identifier
                    && matches!(selected, Some(Type::Object { .. }))
                {
                    if self.js_parameter_types.insert(symbol, Type::Dyn) != Some(Type::Dyn) {
                        changed = true;
                    }
                    continue;
                }
                let published_concrete = valid
                    && parameter_index.is_some_and(|index| {
                        self.declared(function)
                            .and_then(|hint| hint.params.get(index))
                            .and_then(|ty| ty.as_ref())
                            .is_some_and(|ty| *ty != Type::Dyn)
                    })
                    && expected_iterable
                        .as_ref()
                        .is_some_and(|expected| inferred.as_ref() == Some(expected));
                if valid
                    && ((erased && !escaping.contains(owner))
                        || generator_iterable
                        || child_borrow
                        || published_concrete
                        || escaping_erased_generator
                        || paired_erased_generator
                        || published_generator_union)
                    && let Some(ty) = selected
                    && self.js_parameter_types.get(&symbol) != Some(&ty)
                {
                    self.js_parameter_types.insert(symbol, ty);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        drop(candidates);
        // A mutable binding has no single call target. Every replacement
        // closure still needs to accept missing arguments at its call sites.
        // Add only absence edges, without specializing the callee.
        let mut assigned_callbacks = HashMap::<u32, Vec<(usize, u32)>>::new();
        for assignment in &assignments {
            let function = receivers::reference_node(assignment.right());
            if !matches!(
                function.kind(),
                SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
            ) || !is_javascript(function)
            {
                continue;
            }
            let binding = self.symbol(assignment.left());
            if binding == 0 {
                continue;
            }
            let owner = self.checker.sym(SymbolId(binding)).value_declaration;
            if owner.is_nil()
                || owner.kind() != SyntaxKind::VariableDeclaration
                || owner.parent().flags().intersects(NodeFlags::CONST)
                || self.declared(owner).is_some()
            {
                continue;
            }
            for (index, param) in receivers::parameters(function).into_iter().enumerate() {
                if param.name().kind() != SyntaxKind::Identifier
                    || !param.dot_dot_dot_token().is_nil()
                {
                    continue;
                }
                let symbol = self.parameter_symbol(param);
                if symbol != 0 {
                    assigned_callbacks
                        .entry(binding)
                        .or_default()
                        .push((index, symbol));
                }
            }
        }
        if !assigned_callbacks.is_empty() {
            for call in &calls {
                let callee = receivers::reference_node(call.expression());
                if callee.kind() != SyntaxKind::Identifier {
                    continue;
                }
                let Some(params) = assigned_callbacks.get(&self.symbol(callee)) else {
                    continue;
                };
                let args = call.arguments().into_iter().collect::<Vec<_>>();
                if !args
                    .iter()
                    .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
                {
                    edges.extend(
                        params
                            .iter()
                            .map(|&(index, symbol)| (symbol, args.get(index).copied())),
                    );
                }
            }
        }
        // Monotone union of every call demand, including chains of parameters.
        // No generated function can freeze its slots from the first call site.
        loop {
            let mut changed = false;
            for (symbol, argument) in &edges {
                if argument.is_some_and(|argument| {
                    receivers::reference_node(argument).kind() == SyntaxKind::NullKeyword
                }) {
                    changed |= self.js_null_parameters.insert(*symbol);
                }
                let declaration = self.checker.sym(SymbolId(*symbol)).value_declaration;
                let published_required = if declaration.is_nil()
                    || declaration.kind() != SyntaxKind::Parameter
                    || !declaration.question_token().is_nil()
                    || !declaration.initializer().is_nil()
                {
                    false
                } else {
                    let function = declaration.parent();
                    let index = receivers::parameters(function)
                        .iter()
                        .position(|candidate| *candidate == declaration);
                    index
                        .and_then(|index| {
                            let hint = self.declared(function)?;
                            if hint.optional.get(index).copied().unwrap_or(false) {
                                return Some(false);
                            }
                            hint.params
                                .get(index)
                                .and_then(|ty| ty.as_ref())
                                .map(|ty| !self.optional_storage(ty))
                        })
                        .unwrap_or(false)
                };
                if published_required {
                    // A paired declaration owns this public call contract.
                    // Closed-world call inference may refine an erased
                    // implementation, but it must not make a required
                    // published parameter optional merely because an alias or
                    // recursive call has an imprecise checker projection.
                    continue;
                }
                if !self.js_absence_parameters.contains(symbol)
                    && argument.is_none_or(|arg| {
                        !self.guarded_capture_site(receivers::reference_node(arg))
                            && self.argument_may_be_absent(arg, &mut HashSet::new())
                    })
                {
                    changed |= self.js_absence_parameters.insert(*symbol);
                }
            }
            for assignment in &assignments {
                let symbol = self.symbol(assignment.left());
                if symbol == 0 || self.absence_assignments.contains(&symbol) {
                    continue;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && !self.guarded_truthy_assignment_site(assignment.right())
                    && self.argument_may_be_absent(assignment.right(), &mut HashSet::new())
                {
                    changed |= self.absence_assignments.insert(symbol);
                }
            }
            for (symbol, value) in &return_edges {
                if !self.absence_returns.contains(symbol)
                    && self.argument_may_be_absent(*value, &mut HashSet::new())
                {
                    changed |= self.absence_returns.insert(*symbol);
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn check_file_symbols(&mut self) {
        let version = [
            self.default_aliases.len(),
            self.commonjs.local_symbols.len(),
            self.commonjs.requires.len(),
        ];
        if self.file_symbols.version != version {
            self.file_symbols = syntax_index::FileSymbols {
                version,
                ..Default::default()
            };
        }
    }

    /// The writes of `symbol` inside `scope`, nested functions included.
    pub(super) fn symbol_writes(&mut self, scope: Node, symbol: u32) -> Vec<syntax_index::Write> {
        self.check_file_symbols();
        let file = get_source_file_of_node(scope);
        if !self.file_symbols.writes.contains_key(&file) {
            let mut symbols = HashMap::<u32, Vec<syntax_index::Write>>::new();
            for write in self.syntax.file_writes(file).values().flatten() {
                let written = self.symbol(write.target);
                if written != 0 {
                    symbols.entry(written).or_default().push(*write);
                }
            }
            // Aliases can bring the writes of several names together.
            for writes in symbols.values_mut() {
                writes.sort_by_key(|write| write.node.pos());
            }
            self.file_symbols
                .writes
                .insert(file, std::rc::Rc::new(symbols));
        }
        self.file_symbols.writes[&file]
            .get(&symbol)
            .map(|writes| syntax_index::inside(writes, scope).collect())
            .unwrap_or_default()
    }

    /// The calls and constructions inside `file` that reach `target`.
    pub(super) fn calls_in_file(&mut self, file: Node, target: u32) -> Vec<Node> {
        self.check_file_symbols();
        if !self.file_symbols.calls.contains_key(&file) {
            let mut functions = Vec::new();
            let mut calls = Vec::new();
            let mut assignments = Vec::new();
            collect(file, &mut functions, &mut calls, &mut assignments);
            let mut targets = HashMap::<u32, Vec<Node>>::new();
            for call in calls {
                let reached = self.call_target(call.expression(), &mut HashSet::new());
                if reached != 0 {
                    targets.entry(reached).or_default().push(call);
                }
            }
            self.file_symbols
                .calls
                .insert(file, std::rc::Rc::new(targets));
        }
        self.file_symbols.calls[&file]
            .get(&target)
            .cloned()
            .unwrap_or_default()
    }

    fn commonjs_destructured_call_target(&mut self, node: Node) -> Option<u32> {
        if node.kind() != SyntaxKind::Identifier {
            return None;
        }
        let lexical = self
            .commonjs_lexical_symbol(node)
            .unwrap_or_else(|| self.checker.get_symbol_at_location(node, false));
        if lexical.0 == 0 {
            return None;
        }
        let checked = self.checker.sym(lexical).value_declaration;
        let binding = if !checked.is_nil()
            && checked.kind() == SyntaxKind::BindingElement
            && checked.parent().kind() == SyntaxKind::ObjectBindingPattern
        {
            checked
        } else {
            // The JavaScript checker may resolve a destructured require use
            // straight to the exported declaration. Recover the lexical
            // binding syntax so the CommonJS module edge remains visible to
            // the closed-world ABI planner.
            self.syntax
                .destructured(get_source_file_of_node(node), node.text())?
        };
        let declaration = binding.parent().parent();
        if declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.initializer().is_nil()
        {
            return None;
        }
        let required = receivers::reference_node(declaration.initializer());
        let file = self.commonjs_require_file(required)?;
        let export = if binding.property_name().is_nil() {
            binding.name().text()
        } else {
            binding.property_name().text()
        };
        file.statements().into_iter().find_map(|statement| {
            (statement.kind() == SyntaxKind::FunctionDeclaration
                && !statement.name().is_nil()
                && statement.name().text() == export)
                .then(|| self.symbol(statement.name()))
                .filter(|symbol| *symbol != 0)
        })
    }

    pub(super) fn call_target(&mut self, node: Node, seen: &mut HashSet<u32>) -> u32 {
        if !self.call_target_caching || !seen.is_empty() {
            return self.call_target_uncached(node, seen);
        }
        if let Some(target) = self.call_target_cache.get(&node) {
            return *target;
        }
        let target = self.call_target_uncached(node, seen);
        self.call_target_cache.insert(node, target);
        target
    }

    fn call_target_uncached(&mut self, node: Node, seen: &mut HashSet<u32>) -> u32 {
        let node = receivers::reference_node(node);
        if node.kind() == SyntaxKind::SuperKeyword {
            let mut owner = node.parent();
            while !owner.is_nil() && owner.kind() != SyntaxKind::Constructor {
                owner = owner.parent();
            }
            if owner.is_nil() {
                return 0;
            }
            let class = owner.parent();
            for clause in class.heritage_clauses().nodes() {
                if clause.token() != SyntaxKind::ExtendsKeyword {
                    continue;
                }
                let types = clause.types().nodes().into_iter().collect::<Vec<_>>();
                if let [base] = types.as_slice() {
                    return self.call_target(base.expression(), seen);
                }
            }
            return 0;
        }
        if node.kind() == SyntaxKind::PropertyAccessExpression {
            let symbol = self.symbol(node.name());
            if symbol == 0 || !seen.insert(symbol) {
                return 0;
            }
            let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
            return if !declaration.is_nil()
                && declaration.kind() == SyntaxKind::MethodDeclaration
                && declaration.parent().kind() == SyntaxKind::ClassDeclaration
            {
                // A JavaScript property access may carry a transient
                // structural property symbol distinct from the declaration
                // symbol. Canonicalize on the method declaration so the
                // whole-program call edge meets the parameter owner.
                self.symbol(declaration.name())
            } else {
                0
            };
        }
        if node.kind() != SyntaxKind::Identifier {
            return 0;
        }
        if let Some(target) = self.commonjs_destructured_call_target(node) {
            return target;
        }
        let lexical = self.checker.get_symbol_at_location(node, false);
        let symbol = if lexical.0 != 0
            && self
                .checker
                .sym(lexical)
                .flags
                .intersects(SymbolFlags::ALIAS)
        {
            // Direct ESM imports must meet the parameter owner registered on
            // the exported declaration. Keeping the local ImportSpecifier
            // symbol here silently drops constructor and function call edges.
            self.checker.get_aliased_symbol(lexical).0
        } else {
            self.symbol(node)
        };
        if symbol == 0 || !seen.insert(symbol) {
            return 0;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && !declaration.initializer().is_nil()
        {
            let initial = receivers::reference_node(declaration.initializer());
            if initial.kind() == SyntaxKind::Identifier {
                // Only immutable aliases denote one target throughout execution.
                if declaration.parent().flags().intersects(NodeFlags::CONST) {
                    return self.call_target(initial, seen);
                }
                return 0;
            }
        }
        symbol
    }

    pub(super) fn bytes_named_key_value(&mut self, node: Node, seen: &mut HashSet<u32>) -> bool {
        let node = primitives::primitive_source(node);
        if node.is_nil() {
            return false;
        }
        match node.kind() {
            SyntaxKind::ElementAccessExpression => {
                self.argument_may_be_absent(node.argument_expression(), &mut HashSet::new())
                    && self.ty(node.expression()).is_ok_and(|ty| {
                        self.native_type_contains(&ty, |arm| matches!(arm, Type::Bytes { .. }))
                    })
            }
            SyntaxKind::Identifier => {
                let symbol = self.symbol(node);
                if symbol == 0 || !seen.insert(symbol) {
                    return false;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && !declaration.initializer().is_nil()
                    && self.bytes_named_key_value(declaration.initializer(), seen)
            }
            SyntaxKind::ConditionalExpression => {
                self.bytes_named_key_value(node.when_true(), &mut seen.clone())
                    || self.bytes_named_key_value(node.when_false(), seen)
            }
            SyntaxKind::BinaryExpression
                if matches!(
                    node.operator_token().kind(),
                    SyntaxKind::QuestionQuestionToken
                        | SyntaxKind::BarBarToken
                        | SyntaxKind::AmpersandAmpersandToken
                ) =>
            {
                self.bytes_named_key_value(node.left(), &mut seen.clone())
                    || self.bytes_named_key_value(node.right(), seen)
            }
            _ => false,
        }
    }

    pub(super) fn argument_may_be_absent(&mut self, node: Node, seen: &mut HashSet<u32>) -> bool {
        if node.is_nil() {
            return true;
        }
        let node = receivers::reference_node(node);
        if node.kind() == SyntaxKind::Identifier && node.text() == "undefined" {
            let symbol = self.symbol(node);
            if symbol == 0
                || self
                    .checker
                    .sym(SymbolId(symbol))
                    .value_declaration
                    .is_nil()
            {
                // Contextual JavaScript return inference can report the global
                // `undefined` identifier as the successful scalar arm. Match
                // expression lowering's global-identifier proof instead of
                // relying only on that contextual checker type.
                return true;
            }
        }
        if is_javascript(node)
            && matches!(
                node.kind(),
                SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
            )
            && self.process_member(node.expression(), "env")
        {
            // Environment reads are optional even with a JSDoc string result.
            return true;
        }
        if self.planned_field_read(node) {
            return true;
        }
        let ty = self.checker.get_type_at_location(node);
        if self.source_has_undefined(ty) {
            return true;
        }
        match node.kind() {
            SyntaxKind::NonNullExpression => self.argument_may_be_absent(node.expression(), seen),
            // A contextual JSDoc schema can hide the actual initializer of
            // a property on a local object. Follow that initializer before
            // committing a JS call to a non-nullable scalar parameter.
            SyntaxKind::PropertyAccessExpression if is_javascript(node) => {
                let receiver = receivers::reference_node(node.expression());
                if receiver.kind() != SyntaxKind::Identifier {
                    return false;
                }
                let symbol = self.symbol(receiver);
                if symbol == 0 || !seen.insert(symbol) {
                    return false;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if declaration.is_nil()
                    || declaration.kind() != SyntaxKind::VariableDeclaration
                    || declaration.initializer().is_nil()
                {
                    return false;
                }
                let initial = receivers::reference_node(declaration.initializer());
                if initial.kind() != SyntaxKind::ObjectLiteralExpression {
                    return false;
                }
                for field in initial.properties() {
                    if field.kind() == SyntaxKind::PropertyAssignment
                        && field.name().kind() == SyntaxKind::Identifier
                        && field.name().text() == node.name().text()
                    {
                        return self.argument_may_be_absent(field.initializer(), seen);
                    }
                }
                false
            }
            SyntaxKind::VoidExpression => true,
            SyntaxKind::CallExpression => {
                let target = self.call_target(node.expression(), &mut HashSet::new());
                target != 0 && self.absence_returns.contains(&target)
            }
            SyntaxKind::Identifier => {
                let symbol = self.symbol(node);
                if self.js_absence_parameters.contains(&symbol)
                    || self.absence_assignments.contains(&symbol)
                {
                    return true;
                }
                if symbol == 0 || !seen.insert(symbol) {
                    return false;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                !declaration.is_nil()
                    && declaration.kind() == SyntaxKind::VariableDeclaration
                    && !declaration.initializer().is_nil()
                    && self.argument_may_be_absent(declaration.initializer(), seen)
            }
            SyntaxKind::ElementAccessExpression => {
                if self
                    .literal_property_key(node.argument_expression())
                    .as_deref()
                    == Some("length")
                {
                    return false;
                }
                let receiver = receivers::reference_node(node.expression());
                let name = if receiver.kind() == SyntaxKind::PropertyAccessExpression {
                    receiver.name()
                } else {
                    receiver
                };
                let symbol = self.symbol(name);
                let source = if symbol != 0 {
                    self.checker.get_type_of_symbol(SymbolId(symbol))
                } else {
                    self.checker.get_type_at_location(receiver)
                };
                let arms = if self.checker.ty(source).flags.intersects(TypeFlags::UNION) {
                    self.checker.ty(source).types().to_vec()
                } else {
                    vec![source]
                };
                let nullable = arms.iter().any(|id| {
                    self.checker
                        .ty(*id)
                        .flags
                        .intersects(TypeFlags::NULL | TypeFlags::UNDEFINED)
                });
                arms.into_iter().any(|id| {
                    (nullable && self.checker.is_array_type(id))
                        || (!self.checker.is_array_type(id)
                            && !self.checker.is_tuple_type(id)
                            && !self.checker.get_index_infos_of_type(id).is_empty())
                })
            }
            SyntaxKind::ConditionalExpression => {
                self.argument_may_be_absent(node.when_true(), &mut seen.clone())
                    || self.argument_may_be_absent(node.when_false(), seen)
            }
            SyntaxKind::BinaryExpression if is_javascript(node) => {
                match node.operator_token().kind() {
                    SyntaxKind::BarBarToken | SyntaxKind::QuestionQuestionToken => {
                        self.argument_may_be_absent(node.right(), seen)
                    }
                    SyntaxKind::AmpersandAmpersandToken => {
                        self.argument_may_be_absent(node.left(), &mut seen.clone())
                            || self.argument_may_be_absent(node.right(), seen)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    pub(super) fn source_has_undefined(&self, ty: TypeId) -> bool {
        let source = self.checker.ty(ty);
        source
            .flags
            .intersects(TypeFlags::UNDEFINED | TypeFlags::VOID)
            || (source.flags.intersects(TypeFlags::UNION)
                && source
                    .types()
                    .iter()
                    .any(|id| self.source_has_undefined(*id)))
    }
}

/// Whether a JavaScript expression can evaluate to a literal `null`: the
/// literal itself, a conditional branch, or a logical operand.
pub(super) fn may_be_null(node: Node) -> bool {
    let node = primitives::primitive_source(node);
    match node.kind() {
        SyntaxKind::NullKeyword => true,
        SyntaxKind::ConditionalExpression => {
            may_be_null(node.when_true()) || may_be_null(node.when_false())
        }
        SyntaxKind::BinaryExpression => {
            matches!(
                node.operator_token().kind(),
                SyntaxKind::BarBarToken
                    | SyntaxKind::QuestionQuestionToken
                    | SyntaxKind::AmpersandAmpersandToken
            ) && (may_be_null(node.left()) || may_be_null(node.right()))
        }
        _ => false,
    }
}
