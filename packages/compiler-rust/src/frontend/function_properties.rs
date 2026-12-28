//! Ordinary data properties retain the owning callable rather than a copied record.
use super::*;

// Only ordinary functions get the default constructor prototype. Arrows,
// async functions and methods have none. Generators use a different object.
pub(super) fn ordinary_prototype(node: Node) -> bool {
    if matches!(
        node.kind(),
        SyntaxKind::PropertyAssignment
            | SyntaxKind::VariableDeclaration
            | SyntaxKind::PropertyDeclaration
    ) && !node.initializer().is_nil()
    {
        return ordinary_prototype(primitives::primitive_source(node.initializer()));
    }
    matches!(
        node.kind(),
        SyntaxKind::FunctionExpression | SyntaxKind::FunctionDeclaration
    ) && node.asterisk_token().is_nil()
        && !node.modifier_flags().intersects(ModifierFlags::ASYNC)
}

pub(super) fn metadata(node: Node) -> Option<ir::FunctionMetadata> {
    Some(ir::FunctionMetadata {
        name: js_function_name(node)?,
        length: js_function_length(node),
        ordinary_prototype: ordinary_prototype(node),
        source: js_function_source(node),
    })
}

/// The function's own spelling, without the declaration modifiers that are
/// not part of it (`export default function f() {}` is `function f() {}`).
fn js_function_source(node: Node) -> String {
    if matches!(
        node.kind(),
        SyntaxKind::PropertyAssignment
            | SyntaxKind::VariableDeclaration
            | SyntaxKind::PropertyDeclaration
    ) && !node.initializer().is_nil()
    {
        return js_function_source(primitives::primitive_source(node.initializer()));
    }
    let text = source_frontend::scanner_util::get_source_text_of_node_from_source_file(
        get_source_file_of_node(node),
        node,
        false,
    );
    let mut text = &text[..];
    while let Some(rest) = [
        "export",
        "default",
        "static",
        "public",
        "private",
        "protected",
    ]
    .iter()
    .find_map(|modifier| {
        text.strip_prefix(modifier)
            .filter(|rest| rest.starts_with(char::is_whitespace))
    }) {
        text = rest.trim_start();
    }
    text.to_string()
}

/// Count source parameters before the first initializer or rest parameter.
/// Optional TypeScript annotations do not affect Function.length. The ABI may
/// include a receiver or synthesized parameters, so count before lowering.
pub(super) fn js_function_length(node: Node) -> usize {
    if matches!(
        node.kind(),
        SyntaxKind::PropertyAssignment
            | SyntaxKind::VariableDeclaration
            | SyntaxKind::PropertyDeclaration
    ) && !node.initializer().is_nil()
    {
        return js_function_length(primitives::primitive_source(node.initializer()));
    }
    receivers::parameters(node)
        .iter()
        .take_while(|p| p.initializer().is_nil() && p.dot_dot_dot_token().is_nil())
        .count()
}

/// The JavaScript `name` a function object receives: its own name, else the
/// NamedEvaluation name of the binding it initializes (variable, identifier
/// assignment, object-literal property, class field, parameter or binding
/// default, `export default`). Member assignments and arguments give "".
pub(super) fn js_function_name(node: Node) -> Option<String> {
    // Functions planned from their binding (an object-literal property, a
    // variable or class field) and methods named by their key.
    if matches!(
        node.kind(),
        SyntaxKind::PropertyAssignment
            | SyntaxKind::VariableDeclaration
            | SyntaxKind::PropertyDeclaration
    ) && !node.initializer().is_nil()
    {
        return js_function_name(primitives::primitive_source(node.initializer()));
    }
    if matches!(
        node.kind(),
        SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
    ) && matches!(
        node.name().kind(),
        SyntaxKind::Identifier | SyntaxKind::StringLiteral | SyntaxKind::NumericLiteral
    ) {
        let prefix = match node.kind() {
            SyntaxKind::GetAccessor => "get ",
            SyntaxKind::SetAccessor => "set ",
            _ => "",
        };
        return Some(format!("{prefix}{}", node.name().text()));
    }
    if !matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration
            | SyntaxKind::FunctionExpression
            | SyntaxKind::ArrowFunction
            | SyntaxKind::ClassDeclaration
            | SyntaxKind::ClassExpression
    ) {
        return None;
    }
    if !node.name().is_nil() && node.name().kind() == SyntaxKind::Identifier {
        return Some(node.name().text().to_string());
    }
    if matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration | SyntaxKind::ClassDeclaration
    ) {
        // `export default function () {}`
        return Some("default".into());
    }
    let mut current = node;
    let mut parent = node.parent();
    while matches!(
        parent.kind(),
        SyntaxKind::ParenthesizedExpression
            | SyntaxKind::AsExpression
            | SyntaxKind::SatisfiesExpression
            | SyntaxKind::TypeAssertionExpression
            | SyntaxKind::NonNullExpression
    ) {
        current = parent;
        parent = parent.parent();
    }
    let key = |name: Node| match name.kind() {
        SyntaxKind::Identifier | SyntaxKind::StringLiteral | SyntaxKind::NumericLiteral => {
            Some(name.text().to_string())
        }
        SyntaxKind::PrivateIdentifier => Some(name.text().to_string()),
        _ => None,
    };
    let inferred = match parent.kind() {
        SyntaxKind::VariableDeclaration
        | SyntaxKind::Parameter
        | SyntaxKind::BindingElement
        | SyntaxKind::PropertyDeclaration
        | SyntaxKind::PropertyAssignment
            if parent.initializer() == current =>
        {
            key(parent.name())
        }
        SyntaxKind::BinaryExpression
            if parent.right() == current
                && matches!(
                    parent.operator_token().kind(),
                    SyntaxKind::EqualsToken
                        | SyntaxKind::BarBarEqualsToken
                        | SyntaxKind::AmpersandAmpersandEqualsToken
                        | SyntaxKind::QuestionQuestionEqualsToken
                )
                && parent.left().kind() == SyntaxKind::Identifier =>
        {
            Some(parent.left().text().to_string())
        }
        SyntaxKind::ExportAssignment => Some("default".into()),
        _ => None,
    };
    Some(inferred.unwrap_or_default())
}

pub(super) fn owning_read(value: &Expr) -> bool {
    matches!(value, Expr::DynKeyGet { value, .. }
        if matches!(value.as_ref(), Expr::DynFrom { value, .. }
            if matches!(value.ty(), Type::Func { .. })))
}

impl Lowerer<'_> {
    fn constructor_property_guard(&mut self, node: Node) -> Result<(), String> {
        if matches!(
            node.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) {
            let source = self.checker.get_type_at_location(node.expression());
            if self.standard_callable_type(source).is_some() {
                return Err(self.refuse(
                    node,
                    "standard constructor properties require their native member adapter",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn function_data_key(&mut self, node: Node, key: &str) -> Result<(), String> {
        self.constructor_property_guard(node)?;
        // Assignment can shadow writable Function.prototype members. Preserve
        // the function's own property instead of treating the write as a call.
        let parent = node.parent();
        if parameter_abi::is_javascript(node)
            && matches!(key, "toString" | "valueOf" | "bind" | "call" | "apply")
            && parent.kind() == SyntaxKind::BinaryExpression
            && parent.operator_token().kind() == SyntaxKind::EqualsToken
            && parent.left() == node
        {
            return Ok(());
        }
        if matches!(
            key,
            "name"
                | "length"
                | "bind"
                | "call"
                | "apply"
                | "caller"
                | "arguments"
                | "constructor"
                | "__proto__"
                | "toString"
                | "valueOf"
                | "hasOwnProperty"
                | "isPrototypeOf"
                | "propertyIsEnumerable"
                | "toLocaleString"
        ) {
            return Err(self.refuse(
                node,
                "intrinsic function properties require their native member contract",
            ));
        }
        Ok(())
    }

    // Only read sites may access the non-writable function metadata. A key
    // in Object.assign or a delete target must still use function_data_key.
    pub(super) fn function_read_key(&mut self, member: Node, key: &str) -> Result<(), String> {
        if matches!(key, "name" | "length")
            || (parameter_abi::is_javascript(member) && matches!(key, "bind" | "call" | "apply"))
        {
            return self.constructor_property_guard(member);
        }
        self.function_data_key(member, key)
    }

    pub(super) fn function_member_key(&mut self, member: Node, read: bool) -> Result<(), String> {
        let key = if member.kind() == SyntaxKind::PropertyAccessExpression {
            Some(member.name().text().to_owned())
        } else {
            self.literal_property_key(member.argument_expression())
        };
        if let Some(key) = key {
            if read {
                return self.function_read_key(member, &key);
            }
            self.function_data_key(member, &key)?;
        } else {
            self.constructor_property_guard(member)?;
        }
        Ok(())
    }
}
