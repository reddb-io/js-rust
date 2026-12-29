//! JavaScript `var`s that a read can reach before their initializer ran.
//!
//! `if (cached) { var entry = load(); } return entry;` declares `entry` for the
//! whole function and leaves it undefined when the branch is skipped. The
//! checker reports the read and then answers with the declared type.
//! The analysis is syntactic: a read is safe when a declaration of the same
//! name runs earlier in a statement list that also contains the read.

use std::collections::{HashMap, HashSet};

use source_frontend::prelude::{Node, NodeFlags, SyntaxKind};

/// One declared name of a `var` and the code that runs only after it.
struct Declared {
    name: Node,
    end: i32,
    scope: Node,
}

pub(super) fn function_like(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration
            | SyntaxKind::FunctionExpression
            | SyntaxKind::ArrowFunction
            | SyntaxKind::MethodDeclaration
            | SyntaxKind::Constructor
            | SyntaxKind::GetAccessor
            | SyntaxKind::SetAccessor
            | SyntaxKind::ClassStaticBlockDeclaration
    )
}

/// The largest part of the function that runs only when `statement` does.
fn scope(statement: Node) -> Node {
    let mut node = statement;
    loop {
        let parent = node.parent();
        let unconditional = match parent.kind() {
            SyntaxKind::SourceFile => return parent,
            SyntaxKind::Block
            | SyntaxKind::DoStatement
            | SyntaxKind::LabeledStatement
            | SyntaxKind::VariableStatement => true,
            // `for (var i = 0; …)` runs whenever the loop is reached.
            SyntaxKind::ForStatement => parent.initializer() == node,
            SyntaxKind::TryStatement => parent.finally_block() == node,
            _ if function_like(parent) => return parent,
            _ => false,
        };
        if !unconditional {
            return if matches!(
                parent.kind(),
                SyntaxKind::CaseClause | SyntaxKind::DefaultClause
            ) {
                parent
            } else {
                node
            };
        }
        node = parent;
    }
}

fn pattern_names(name: Node, found: &mut Vec<Node>) {
    match name.kind() {
        SyntaxKind::Identifier => found.push(name),
        SyntaxKind::ObjectBindingPattern | SyntaxKind::ArrayBindingPattern => {
            for element in name.elements() {
                if element.kind() == SyntaxKind::BindingElement && !element.name().is_nil() {
                    pattern_names(element.name(), found);
                }
            }
        }
        _ => {}
    }
}

fn declarations(node: Node, found: &mut Vec<Declared>) {
    if node.kind() == SyntaxKind::VariableDeclarationList
        && !node.flags().intersects(NodeFlags::LET | NodeFlags::CONST)
    {
        let head = matches!(
            node.parent().kind(),
            SyntaxKind::ForOfStatement | SyntaxKind::ForInStatement
        );
        let scope = if head { node.parent() } else { scope(node) };
        for declaration in node.declarations().nodes() {
            if head || !declaration.initializer().is_nil() {
                let mut names = Vec::new();
                pattern_names(declaration.name(), &mut names);
                found.extend(names.into_iter().map(|name| Declared {
                    name,
                    end: declaration.end(),
                    scope,
                }));
            }
        }
    }
    node.for_each_child(&mut |child| {
        if !function_like(child) {
            declarations(child, found);
        }
        false
    });
}

/// Whether an identifier only names a property or declares something.
pub(super) fn names_only(node: Node) -> bool {
    let parent = node.parent();
    match parent.kind() {
        SyntaxKind::PropertyAccessExpression
        | SyntaxKind::PropertyAssignment
        | SyntaxKind::PropertyDeclaration
        | SyntaxKind::MethodDeclaration
        | SyntaxKind::GetAccessor
        | SyntaxKind::SetAccessor
        | SyntaxKind::VariableDeclaration
        | SyntaxKind::Parameter
        | SyntaxKind::FunctionDeclaration
        | SyntaxKind::FunctionExpression
        | SyntaxKind::ClassDeclaration
        | SyntaxKind::ClassExpression => parent.name() == node,
        SyntaxKind::BindingElement => parent.name() == node || parent.property_name() == node,
        SyntaxKind::LabeledStatement
        | SyntaxKind::BreakStatement
        | SyntaxKind::ContinueStatement => true,
        // A plain assignment stores without reading.
        SyntaxKind::BinaryExpression => {
            parent.left() == node && parent.operator_token().kind() == SyntaxKind::EqualsToken
        }
        _ => false,
    }
}

fn contains(scope: Node, node: Node) -> bool {
    scope.pos() <= node.pos() && node.end() <= scope.end()
}

fn reads(
    node: Node,
    nested: bool,
    declared: &mut HashMap<String, Vec<Declared>>,
    found: &mut Vec<Node>,
) {
    if declared.is_empty() {
        return;
    }
    if node.kind() == SyntaxKind::Identifier {
        let open = declared.get(node.text()).is_some_and(|places| {
            !places.iter().any(|place| {
                // A closure runs later than the code around it.
                contains(place.scope, node) && (nested || place.end <= node.pos())
            })
        });
        if open && !names_only(node) {
            let places = declared.remove(node.text()).expect("a declared name");
            found.push(places[0].name);
        }
        return;
    }
    node.for_each_child(&mut |child| {
        reads(child, nested || function_like(child), declared, found);
        false
    });
}

/// The function, or file, whose code `node` belongs to.
pub(super) fn owner(node: Node) -> Node {
    let mut node = node.parent();
    while node.kind() != SyntaxKind::SourceFile && !function_like(node) {
        node = node.parent();
    }
    node
}

/// The `(function, name)` pairs in `watched` that the function itself reads
/// after the given position.
pub(super) fn own_reads(
    file: Node,
    watched: &HashMap<(Node, String), i32>,
    found: &mut HashSet<(Node, String)>,
) {
    fn walk(
        node: Node,
        owner: Node,
        watched: &HashMap<(Node, String), i32>,
        found: &mut HashSet<(Node, String)>,
    ) {
        if node.kind() == SyntaxKind::Identifier {
            let key = (owner, node.text().to_string());
            if watched.get(&key).is_some_and(|end| *end <= node.pos()) && !names_only(node) {
                found.insert(key);
            }
            return;
        }
        let owner = if function_like(node) { node } else { owner };
        node.for_each_child(&mut |child| {
            walk(child, owner, watched, found);
            false
        });
    }
    walk(file, file, watched, found);
}

fn visit(node: Node, found: &mut Vec<Node>) {
    if node.kind() == SyntaxKind::SourceFile || function_like(node) {
        let mut names = Vec::new();
        node.for_each_child(&mut |child| {
            if !function_like(child) {
                declarations(child, &mut names);
            }
            false
        });
        let mut declared = HashMap::<String, Vec<Declared>>::new();
        for name in names {
            declared
                .entry(name.name.text().to_string())
                .or_default()
                .push(name);
        }
        node.for_each_child(&mut |child| {
            reads(child, function_like(child), &mut declared, found);
            false
        });
    }
    node.for_each_child(&mut |child| {
        visit(child, found);
        false
    });
}

/// The declared names in `file` that something may read as undefined.
pub(super) fn unassigned_vars(file: Node, found: &mut Vec<Node>) {
    visit(file, found);
}
