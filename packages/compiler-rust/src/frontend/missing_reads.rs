//! Element reads of JavaScript that may find nothing.
//!
//! `const value = pair.split("=")[1]` is `undefined` for a pair without a
//! value, yet the checker calls it a string, and `if (value)` is how the
//! program asks. A read whose result something looks at therefore has no
//! static type, and neither has the variable, property or function result that
//! takes it over. Reads under a condition on the length of the array keep the
//! type of its elements, and so do those whose value only serves uses that an
//! absent one could not survive (`items[0].run()`).

use source_frontend::{
    checker::Checker,
    flags::TypeFlags,
    prelude::{Node, SyntaxKind, TypeId},
};

use super::{hoisted_reads, primitives};

/// What takes over the value of an element read.
pub(super) enum Taker {
    /// An expression that looks at it.
    Expression,
    /// The declaration of a variable or the property of an object literal.
    Declaration(Node),
    /// An assignment.
    Assignment(Node),
    /// The function that returns it.
    Function(Node),
}

/// Whether the syntax of `node` is an element read rather than a write.
pub(super) fn candidate(node: Node) -> bool {
    if node.kind() != SyntaxKind::ElementAccessExpression || !node.question_dot_token().is_nil() {
        return false;
    }
    let parent = node.parent();
    match parent.kind() {
        SyntaxKind::BinaryExpression => {
            parent.left() != node || !assignment(parent.operator_token().kind())
        }
        SyntaxKind::DeleteExpression
        | SyntaxKind::PostfixUnaryExpression
        | SyntaxKind::ForInStatement
        | SyntaxKind::ForOfStatement
        | SyntaxKind::ArrayLiteralExpression
        | SyntaxKind::SpreadElement => false,
        SyntaxKind::PropertyAccessExpression
        | SyntaxKind::ElementAccessExpression
        | SyntaxKind::CallExpression
        | SyntaxKind::NewExpression => {
            parent.expression() != node || !parent.question_dot_token().is_nil()
        }
        _ => true,
    }
}

fn assignment(operator: SyntaxKind) -> bool {
    super::local_storage::local_assignment_operator(operator)
}

/// Who takes over the value of `read`, unless it cannot be missing or nobody
/// would notice.
pub(super) fn taker(checker: &mut Checker, read: Node) -> Option<Taker> {
    let array = checker.get_type_at_location(read.expression());
    if checker.ty(array).flags.intersects(TypeFlags::ANY) {
        return None;
    }
    let array = checker.get_non_nullable_type(array);
    if !checker.is_array_type(array) {
        return None;
    }
    let element = checker.get_element_type_of_array_type(array);
    let open = TypeFlags::ANY | TypeFlags::UNKNOWN | TypeFlags::NEVER;
    if element == TypeId::NIL || checker.ty(element).flags.intersects(open) {
        return None;
    }
    let index = checker.get_type_at_location(read.argument_expression());
    if !checker
        .ty(index)
        .flags
        .intersects(TypeFlags::NUMBER_LIKE | TypeFlags::ANY)
    {
        return None;
    }
    let taker = follow(checker, read)?;
    (!bounded(checker, read)).then_some(taker)
}

fn follow(checker: &mut Checker, read: Node) -> Option<Taker> {
    let mut value = read;
    loop {
        let parent = value.parent();
        match parent.kind() {
            SyntaxKind::ParenthesizedExpression => value = parent,
            SyntaxKind::ConditionalExpression if parent.condition() != value => value = parent,
            SyntaxKind::BinaryExpression
                if parent.right() == value && logical(parent.operator_token().kind()) =>
            {
                value = parent;
            }
            SyntaxKind::BinaryExpression
                if parent.right() == value
                    && parent.operator_token().kind() == SyntaxKind::EqualsToken =>
            {
                let target = primitives::primitive_source(parent.left());
                let noticed = match target.kind() {
                    SyntaxKind::PropertyAccessExpression => true,
                    SyntaxKind::Identifier => {
                        looks_at(parent) || {
                            let symbol = checker.get_symbol_at_location(target, false);
                            symbol.0 != 0
                                && looked_at(checker.sym(symbol).value_declaration, target)
                        }
                    }
                    _ => false,
                };
                return noticed.then_some(Taker::Assignment(parent));
            }
            SyntaxKind::VariableDeclaration => {
                return (parent.initializer() == value
                    && parent.type_().is_nil()
                    && parent.name().kind() == SyntaxKind::Identifier
                    && looked_at(parent, parent.name()))
                .then_some(Taker::Declaration(parent));
            }
            SyntaxKind::PropertyAssignment => {
                return (parent.initializer() == value
                    && parent.name().kind() == SyntaxKind::Identifier)
                    .then_some(Taker::Declaration(parent));
            }
            SyntaxKind::ReturnStatement => {
                let function = hoisted_reads::owner(parent);
                return (matches!(
                    function.kind(),
                    SyntaxKind::FunctionDeclaration
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::MethodDeclaration
                        | SyntaxKind::GetAccessor
                ) && function.asterisk_token().is_nil())
                .then_some(Taker::Function(function));
            }
            SyntaxKind::ArrowFunction => return Some(Taker::Function(parent)),
            _ => return looks_at(value).then_some(Taker::Expression),
        }
    }
}

fn logical(operator: SyntaxKind) -> bool {
    matches!(
        operator,
        SyntaxKind::BarBarToken
            | SyntaxKind::AmpersandAmpersandToken
            | SyntaxKind::QuestionQuestionToken
    )
}

/// Whether the parent of `value` tells an absent value from a present one
/// and goes on. Arithmetic does not: a missing number is NaN there.
fn looks_at(value: Node) -> bool {
    let parent = value.parent();
    match parent.kind() {
        SyntaxKind::ParenthesizedExpression => looks_at(parent),
        SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression => {
            parent.expression() == value && !parent.question_dot_token().is_nil()
        }
        SyntaxKind::CallExpression | SyntaxKind::NewExpression => {
            parent.expression() != value || !parent.question_dot_token().is_nil()
        }
        SyntaxKind::ConditionalExpression => {
            parent.condition() == value || looks_at(parent)
        }
        SyntaxKind::BinaryExpression => {
            let operator = parent.operator_token().kind();
            match operator {
                SyntaxKind::EqualsEqualsToken
                | SyntaxKind::EqualsEqualsEqualsToken
                | SyntaxKind::ExclamationEqualsToken
                | SyntaxKind::ExclamationEqualsEqualsToken
                | SyntaxKind::InstanceOfKeyword => true,
                SyntaxKind::EqualsToken => parent.right() == value,
                SyntaxKind::CommaToken => parent.right() == value && looks_at(parent),
                _ => logical(operator),
            }
        }
        SyntaxKind::PrefixUnaryExpression => parent.operator() == SyntaxKind::ExclamationToken,
        SyntaxKind::TypeOfExpression
        | SyntaxKind::IfStatement
        | SyntaxKind::WhileStatement
        | SyntaxKind::DoStatement
        | SyntaxKind::SwitchStatement
        | SyntaxKind::ReturnStatement
        | SyntaxKind::ArrowFunction
        | SyntaxKind::VariableDeclaration
        | SyntaxKind::PropertyAssignment
        | SyntaxKind::ShorthandPropertyAssignment
        | SyntaxKind::TemplateSpan
        | SyntaxKind::YieldExpression
        | SyntaxKind::ArrayLiteralExpression => true,
        SyntaxKind::ForStatement => parent.condition() == value,
        _ => false,
    }
}

/// Whether a read of the declared variable looks at its value.
fn looked_at(declaration: Node, name: Node) -> bool {
    fn walk(node: Node, name: &str) -> bool {
        if node.kind() == SyntaxKind::Identifier {
            return node.text() == name
                && !hoisted_reads::names_only(node)
                && looks_at(node);
        }
        node.for_each_child(&mut |child| walk(child, name))
    }
    !declaration.is_nil() && walk(hoisted_reads::owner(declaration), name.text())
}

/// A name or a chain of properties that starts at one.
fn same_reference(left: Node, right: Node) -> bool {
    let left = primitives::primitive_source(left);
    let right = primitives::primitive_source(right);
    left.kind() == right.kind()
        && match left.kind() {
            SyntaxKind::ThisKeyword => true,
            SyntaxKind::Identifier => left.text() == right.text(),
            SyntaxKind::PropertyAccessExpression => {
                left.name().text() == right.name().text()
                    && same_reference(left.expression(), right.expression())
            }
            _ => false,
        }
}

/// Whether `node` mentions the length of `array`, directly or through a
/// variable that started with it.
fn mentions_length(checker: &mut Checker, node: Node, array: Node, deep: bool) -> bool {
    if node.is_nil() {
        return false;
    }
    if node.kind() == SyntaxKind::PropertyAccessExpression && node.name().text() == "length" {
        return same_reference(node.expression(), array);
    }
    if node.kind() == SyntaxKind::Identifier {
        if !deep || hoisted_reads::names_only(node) {
            return false;
        }
        let symbol = checker.get_symbol_at_location(node, false);
        if symbol.0 == 0 {
            return false;
        }
        let declaration = checker.sym(symbol).value_declaration;
        return !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && mentions_length(checker, declaration.initializer(), array, false);
    }
    node.for_each_child(&mut |child| mentions_length(checker, child, array, deep))
}

/// Whether a condition around `read` compares its index with the length of
/// the array. An index computed from another one may still be out of range.
fn bounded(checker: &mut Checker, read: Node) -> bool {
    let index = primitives::primitive_source(read.argument_expression());
    if !matches!(
        index.kind(),
        SyntaxKind::Identifier | SyntaxKind::NumericLiteral
    ) {
        return false;
    }
    let array = read.expression();
    let mut inner = read;
    loop {
        let outer = inner.parent();
        let conditions = match outer.kind() {
            SyntaxKind::SourceFile => return false,
            SyntaxKind::ForStatement if outer.initializer() != inner => {
                vec![outer.condition(), outer.initializer()]
            }
            SyntaxKind::WhileStatement | SyntaxKind::DoStatement | SyntaxKind::IfStatement
                if outer.expression() != inner =>
            {
                vec![outer.expression()]
            }
            SyntaxKind::ConditionalExpression if outer.condition() != inner => {
                vec![outer.condition()]
            }
            SyntaxKind::BinaryExpression
                if outer.right() == inner && logical(outer.operator_token().kind()) =>
            {
                vec![outer.left()]
            }
            _ if hoisted_reads::function_like(outer) => return false,
            _ => Vec::new(),
        };
        if conditions
            .into_iter()
            .any(|condition| mentions_length(checker, condition, array, true))
        {
            return true;
        }
        inner = outer;
    }
}
