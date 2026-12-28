//! JavaScript that stores its own function into a builtin object:
//! `process.chdir = function (dir) { … }`, `fs.close = wrap(fs.close)`.
//!
//! A call or read of a builtin member is normally the builtin itself. Once a
//! program replaces the member, every read of it goes through the object. A
//! name destructured from the module holds what the member was at that time.
use std::collections::{HashMap, HashSet};

use source_frontend::prelude::{Node, SymbolId, SyntaxKind};

use super::{Expr, Lowerer, Type, builtins, parameter_abi, primitives};

type Member = (&'static str, String);

#[derive(Default)]
pub(super) struct ReplacedMembers {
    members: HashSet<Member>,
    /// Names destructured from a module, by symbol.
    bindings: HashMap<u32, Member>,
}

/// The name that `node`, a member access, reads.
fn member_name(node: Node) -> Option<String> {
    match node.kind() {
        SyntaxKind::PropertyAccessExpression => Some(node.name().text().to_owned()),
        SyntaxKind::ElementAccessExpression => {
            let key = primitives::primitive_source(node.argument_expression());
            matches!(
                key.kind(),
                SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
            )
            .then(|| key.text().to_owned())
        }
        _ => None,
    }
}

/// Whether `target` may be a member of a builtin object.
pub(super) fn candidate(target: Node) -> bool {
    matches!(
        target.kind(),
        SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
    ) && matches!(
        target.expression().kind(),
        SyntaxKind::Identifier | SyntaxKind::CallExpression
    )
}

impl Lowerer<'_> {
    /// Finds the builtin functions that the program replaces. Every builtin
    /// name is bound by now.
    pub(super) fn plan_replaced_members(&mut self) {
        let mut replaced = ReplacedMembers::default();
        let reassigned = self.reassigned.clone();
        for target in &reassigned.members {
            let Some(module) = self.native_namespace(target.expression()) else {
                continue;
            };
            let Some(name) = member_name(*target) else {
                continue;
            };
            // These have writers of their own.
            let stored = builtins::property(module, &name).is_some()
                || matches!(name.as_str(), "exitCode" | "globalAgent" | "title");
            if !stored {
                replaced.members.insert((module, name));
            }
        }
        if replaced.members.is_empty() {
            return;
        }
        for (symbol, member) in self.native_functions.iter() {
            // An import of an ES module keeps the builtin.
            let destructured =
                self.checker
                    .sym(SymbolId(*symbol))
                    .declarations
                    .iter()
                    .any(|declaration| {
                        !declaration.is_nil()
                            && matches!(
                                declaration.kind(),
                                SyntaxKind::BindingElement | SyntaxKind::VariableDeclaration
                            )
                            && parameter_abi::is_javascript(*declaration)
                    });
            if destructured && replaced.members.contains(member) {
                replaced.bindings.insert(*symbol, member.clone());
            }
        }
        for symbol in replaced.bindings.keys() {
            self.native_functions.remove(symbol);
            self.native_dynamic_values.insert(*symbol);
        }
        self.replaced = std::rc::Rc::new(replaced);
    }

    /// Whether `node`, which names the builtin `module`, is the object of a
    /// member that the program replaces.
    pub(super) fn reads_replaced_member(&self, node: Node, module: &'static str) -> bool {
        if self.replaced.members.is_empty() || !parameter_abi::is_javascript(node) {
            return false;
        }
        let member = node.parent();
        !member.is_nil()
            && candidate(member)
            && member.expression() == node
            && member_name(member)
                .is_some_and(|name| self.replaced.members.contains(&(module, name)))
    }

    /// The value that destructuring gives the name `pattern` when the program
    /// replaces the member.
    pub(super) fn replaced_member_value(&mut self, pattern: Node) -> Result<Option<Expr>, String> {
        if self.replaced.bindings.is_empty() {
            return Ok(None);
        }
        let symbol = self.native_symbol(pattern);
        let Some((module, member)) = self.replaced.bindings.get(&symbol).cloned() else {
            return Ok(None);
        };
        let namespace = self.native_module_namespace_value(pattern, module)?;
        let key = Expr::StrLit {
            value: member,
            r#type: Type::String,
            loc: self.loc(pattern),
        };
        Ok(Some(self.dynamic_get(pattern, namespace, key)))
    }
}
