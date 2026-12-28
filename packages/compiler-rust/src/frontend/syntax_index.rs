//! Name lookups over a file's syntax, computed once per file.
//!
//! Lowering asks for every JavaScript variable whether some assignment gives
//! it another kind of value. A walk of the variable's scope per question is
//! quadratic in the size of a bundle. The syntax never changes, so an entry
//! stays valid; everything that depends on the checker or on lowering state
//! (such as symbols) is left to the caller.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use source_frontend::prelude::{Node, NodeFlags, SyntaxKind, get_source_file_of_node};

use super::{primitives, updates::compound_operator};

type ByName = Rc<HashMap<String, Vec<Node>>>;

/// One written identifier and the expression or loop that writes it.
#[derive(Clone, Copy)]
pub(super) struct Write {
    pub(super) node: Node,
    pub(super) target: Node,
}

/// Checkpoints of the lowerer share one index.
#[derive(Clone, Default)]
pub(super) struct SyntaxIndex(Rc<RefCell<Tables>>);

#[derive(Default)]
struct Tables {
    /// Source file -> name -> writes by position.
    writes: HashMap<Node, Rc<HashMap<String, Vec<Write>>>>,
    /// Source file -> name -> the `object.name` that an assignment stores to.
    members: HashMap<Node, ByName>,
    /// Block -> name -> the names declared by its `let` and `const`.
    lexical: HashMap<Node, ByName>,
    /// Source file -> name -> `const { name } = value` elements of its own
    /// statements.
    destructured: HashMap<Node, ByName>,
}

impl SyntaxIndex {
    /// The `name = value` expressions inside `scope`, nested functions
    /// included.
    pub(super) fn assignments(&self, scope: Node, name: &str) -> Vec<Node> {
        if scope.is_nil() {
            return Vec::new();
        }
        let names = self.file_writes(get_source_file_of_node(scope));
        let Some(writes) = names.get(name) else {
            return Vec::new();
        };
        inside(writes, scope)
            .filter(|write| {
                write.node.kind() == SyntaxKind::BinaryExpression
                    && write.node.operator_token().kind() == SyntaxKind::EqualsToken
                    && primitives::primitive_source(write.node.left()) == write.target
            })
            .map(|write| write.node)
            .collect()
    }

    /// Every write of an identifier in `file` by name: assignments, updates
    /// and the targets of `for` loops.
    pub(super) fn file_writes(&self, file: Node) -> Rc<HashMap<String, Vec<Write>>> {
        fn targets(node: Node, write: Node, found: &mut HashMap<String, Vec<Write>>) {
            let node = primitives::primitive_source(node);
            if node.is_nil() {
                return;
            }
            match node.kind() {
                SyntaxKind::Identifier => found
                    .entry(node.text().to_string())
                    .or_default()
                    .push(Write {
                        node: write,
                        target: node,
                    }),
                SyntaxKind::ArrayLiteralExpression
                | SyntaxKind::ObjectLiteralExpression
                | SyntaxKind::ArrayBindingPattern
                | SyntaxKind::ObjectBindingPattern => {
                    node.for_each_child(&mut |child| {
                        targets(child, write, found);
                        false
                    });
                }
                _ => {}
            }
        }
        fn collect(node: Node, found: &mut HashMap<String, Vec<Write>>) {
            if node.is_nil() {
                return;
            }
            match node.kind() {
                SyntaxKind::BinaryExpression => {
                    let operator = node.operator_token().kind();
                    if compound_operator(operator).is_some()
                        || matches!(
                            operator,
                            SyntaxKind::EqualsToken
                                | SyntaxKind::QuestionQuestionEqualsToken
                                | SyntaxKind::BarBarEqualsToken
                                | SyntaxKind::AmpersandAmpersandEqualsToken
                        )
                    {
                        targets(node.left(), node, found);
                    }
                }
                SyntaxKind::PrefixUnaryExpression | SyntaxKind::PostfixUnaryExpression
                    if matches!(
                        node.operator(),
                        SyntaxKind::PlusPlusToken | SyntaxKind::MinusMinusToken
                    ) =>
                {
                    targets(node.operand(), node, found);
                }
                SyntaxKind::ForInStatement | SyntaxKind::ForOfStatement => {
                    targets(node.initializer(), node, found);
                }
                _ => {}
            }
            node.for_each_child(&mut |child| {
                collect(child, found);
                false
            });
        }
        Rc::clone(self.0.borrow_mut().writes.entry(file).or_insert_with(|| {
            let mut found = HashMap::<String, Vec<Write>>::new();
            collect(file, &mut found);
            for writes in found.values_mut() {
                writes.sort_by_key(|write| write.node.pos());
            }
            Rc::new(found)
        }))
    }

    /// Every `object.name = value` in `file` by name.
    pub(super) fn member_writes(&self, file: Node) -> ByName {
        fn collect(node: Node, found: &mut HashMap<String, Vec<Node>>) {
            if node.kind() == SyntaxKind::BinaryExpression
                && node.operator_token().kind() == SyntaxKind::EqualsToken
            {
                let target = primitives::primitive_source(node.left());
                if target.kind() == SyntaxKind::PropertyAccessExpression {
                    found
                        .entry(target.name().text().to_string())
                        .or_default()
                        .push(target);
                }
            }
            node.for_each_child(&mut |child| {
                collect(child, found);
                false
            });
        }
        Rc::clone(self.0.borrow_mut().members.entry(file).or_insert_with(|| {
            let mut found = HashMap::new();
            collect(file, &mut found);
            Rc::new(found)
        }))
    }

    /// The first `let` or `const` of `block` itself that declares `name`.
    pub(super) fn lexical_declaration(&self, block: Node, name: &str) -> Option<Node> {
        let names = Rc::clone(
            self.0
                .borrow_mut()
                .lexical
                .entry(block)
                .or_insert_with(|| {
                    let mut found = HashMap::<String, Vec<Node>>::new();
                    for statement in block.statements() {
                        if statement.kind() != SyntaxKind::VariableStatement {
                            continue;
                        }
                        let list = statement.declaration_list();
                        if !list.flags().intersects(NodeFlags::LET | NodeFlags::CONST) {
                            continue;
                        }
                        for declaration in list.declarations().nodes() {
                            let name = declaration.name();
                            if name.kind() == SyntaxKind::Identifier {
                                found.entry(name.text().to_string()).or_default().push(name);
                            }
                        }
                    }
                    Rc::new(found)
                }),
        );
        names.get(name)?.first().copied()
    }

    /// The first top-level destructuring element of `file` that binds `name`.
    pub(super) fn destructured(&self, file: Node, name: &str) -> Option<Node> {
        let names = Rc::clone(
            self.0
                .borrow_mut()
                .destructured
                .entry(file)
                .or_insert_with(|| {
                    let mut found = HashMap::<String, Vec<Node>>::new();
                    for statement in file.statements() {
                        if statement.kind() != SyntaxKind::VariableStatement {
                            continue;
                        }
                        for declaration in statement.declaration_list().declarations().nodes() {
                            if declaration.name().kind() != SyntaxKind::ObjectBindingPattern {
                                continue;
                            }
                            for element in declaration.name().elements() {
                                let name = element.name();
                                if name.kind() == SyntaxKind::Identifier {
                                    found
                                        .entry(name.text().to_string())
                                        .or_default()
                                        .push(element);
                                }
                            }
                        }
                    }
                    Rc::new(found)
                }),
        );
        names.get(name)?.first().copied()
    }
}

/// The writes of a position-ordered list that lie inside `scope`.
pub(super) fn inside(writes: &[Write], scope: Node) -> impl Iterator<Item = Write> {
    let first = writes.partition_point(|write| write.node.pos() < scope.pos());
    writes[first..]
        .iter()
        .take_while(move |write| write.node.pos() < scope.end())
        .filter(move |write| write.node.end() <= scope.end())
        .copied()
}

/// Calls and writes of each file by the symbol they reach. Resolving one
/// reads the alias tables of the module inventories, which only grow, so
/// their sizes tell whether an entry is still right.
#[derive(Clone, Default)]
pub(super) struct FileSymbols {
    pub(super) version: [usize; 3],
    pub(super) calls: HashMap<Node, Rc<HashMap<u32, Vec<Node>>>>,
    pub(super) writes: HashMap<Node, Rc<HashMap<u32, Vec<Write>>>>,
}
