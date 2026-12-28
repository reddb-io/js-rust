//! JavaScript parameters whose default value names the wrong type.
//!
//! `function write(file, encoding = "utf8")` says what `encoding` is when the
//! caller leaves it out, and nothing about what a caller may pass: an options
//! object, for instance. The type of the default holds only where every call
//! of the function is known and agrees with it.

use std::collections::{HashMap, HashSet};

use source_frontend::{
    checker::Checker,
    flags::{ModifierFlags, TypeFlags},
    prelude::{Node, SymbolId, SyntaxKind},
};

use super::{hoisted_reads, primitives};

/// A parameter, or a name in the pattern of one, whose type is the type of a
/// default value.
pub(super) fn candidate(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::Parameter | SyntaxKind::BindingElement
    ) && !node.initializer().is_nil()
        && node.name().kind() == SyntaxKind::Identifier
        && scalar(node.initializer())
        && {
            let parameter = parameter(node);
            !parameter.is_nil() && parameter.type_().is_nil()
        }
}

/// The parameter that `node` is or is part of.
pub(super) fn parameter(node: Node) -> Node {
    let mut node = node;
    while matches!(
        node.kind(),
        SyntaxKind::BindingElement
            | SyntaxKind::ObjectBindingPattern
            | SyntaxKind::ArrayBindingPattern
    ) {
        node = node.parent();
    }
    if node.kind() == SyntaxKind::Parameter {
        node
    } else {
        Node::NIL
    }
}

fn scalar(value: Node) -> bool {
    let value = primitives::primitive_source(value);
    matches!(
        value.kind(),
        SyntaxKind::StringLiteral
            | SyntaxKind::NoSubstitutionTemplateLiteral
            | SyntaxKind::TemplateExpression
            | SyntaxKind::NumericLiteral
            | SyntaxKind::BigIntLiteral
            | SyntaxKind::TrueKeyword
            | SyntaxKind::FalseKeyword
            | SyntaxKind::PrefixUnaryExpression
    )
}

/// The name through which `function` can be called.
fn name(function: Node) -> Option<Node> {
    if function.kind() == SyntaxKind::FunctionDeclaration {
        let exported = function
            .modifier_flags()
            .intersects(ModifierFlags::EXPORT | ModifierFlags::DEFAULT);
        return (!exported && !function.name().is_nil()).then(|| function.name());
    }
    let parent = function.parent();
    (matches!(
        function.kind(),
        SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
    ) && parent.kind() == SyntaxKind::VariableDeclaration
        && parent.name().kind() == SyntaxKind::Identifier)
        .then(|| parent.name())
}

/// Every place that mentions one of the wanted names.
fn mentions(node: Node, wanted: &HashSet<String>, found: &mut HashMap<String, Vec<Node>>) {
    if node.kind() == SyntaxKind::Identifier {
        if wanted.contains(node.text()) && !hoisted_reads::names_only(node) {
            found.entry(node.text().to_string()).or_default().push(node);
        }
        return;
    }
    node.for_each_child(&mut |child| {
        mentions(child, wanted, found);
        false
    });
}

/// Whether the call that `mention` is part of passes `declared` or nothing.
fn agrees(checker: &mut Checker, mention: Node, index: usize, parameter: Node) -> bool {
    let call = mention.parent();
    if call.kind() != SyntaxKind::CallExpression || call.expression() != mention {
        return false;
    }
    let arguments = call.arguments().into_iter().collect::<Vec<_>>();
    if arguments
        .iter()
        .take(index + 1)
        .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
    {
        return false;
    }
    let Some(argument) = arguments.get(index) else {
        return true;
    };
    let passed = checker.get_type_at_location(*argument);
    if checker
        .ty(passed)
        .flags
        .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN)
    {
        return false;
    }
    let symbol = checker.get_symbol_at_location(parameter.name(), false);
    let declared = checker.get_type_of_symbol(symbol);
    let passed = checker.get_non_nullable_type(passed);
    checker.is_type_assignable_to(passed, declared)
}

fn mentioned(checker: &mut Checker, mention: Node) -> SymbolId {
    if mention.parent().kind() == SyntaxKind::ShorthandPropertyAssignment {
        checker.get_shorthand_assignment_value_symbol(mention.parent())
    } else {
        checker.get_symbol_at_location(mention, false)
    }
}

/// The candidates that may receive something else than their default value
/// suggests.
pub(super) fn open(checker: &mut Checker, candidates: Vec<Node>, files: &[Node]) -> Vec<Node> {
    let wanted = candidates
        .iter()
        .filter(|node| node.kind() == SyntaxKind::Parameter)
        .filter_map(|node| name(node.parent()))
        .map(|name| name.text().to_string())
        .collect::<HashSet<_>>();
    let mut found = HashMap::new();
    if !wanted.is_empty() {
        for file in files {
            mentions(*file, &wanted, &mut found);
        }
    }
    candidates
        .into_iter()
        .filter(|node| {
            // The caller of a callback already gave it a type.
            let function = parameter(*node).parent();
            if super::reassigned_types::is_argument(function) {
                return false;
            }
            if node.kind() == SyntaxKind::BindingElement {
                return true;
            }
            let Some(name) = name(function) else {
                return true;
            };
            let symbol = checker.get_symbol_at_location(name, false);
            let index = function
                .parameters()
                .into_iter()
                .position(|parameter| parameter == *node)
                .unwrap_or_default();
            found
                .get(name.text())
                .into_iter()
                .flatten()
                .any(|mention| {
                    mentioned(checker, *mention) == symbol
                        && !agrees(checker, *mention, index, *node)
                })
        })
        .collect()
}
