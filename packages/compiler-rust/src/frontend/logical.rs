//! Logical operators select owning operand values through the portable IR.
use super::*;

impl Lowerer<'_> {
    fn logical_boolean_context(&self, node: Node) -> bool {
        let parent = node.parent();
        match parent.kind() {
            SyntaxKind::ConditionalExpression => parent.condition() == node,
            SyntaxKind::IfStatement | SyntaxKind::WhileStatement | SyntaxKind::DoStatement => {
                parent.expression() == node
            }
            _ => false,
        }
    }

    /// `F || (F = {})`, how TypeScript merges a namespace into a function or
    /// class. A declaration is already bound, so the fallback never runs, and
    /// its empty object has no representation as that function.
    fn namespace_merge_fallback(&mut self, node: Node) -> bool {
        let name = node.left();
        let mut fallback = node.right();
        while fallback.kind() == SyntaxKind::ParenthesizedExpression {
            fallback = fallback.expression();
        }
        if name.kind() != SyntaxKind::Identifier
            || fallback.kind() != SyntaxKind::BinaryExpression
            || fallback.operator_token().kind() != SyntaxKind::EqualsToken
            || fallback.right().kind() != SyntaxKind::ObjectLiteralExpression
            || !fallback.right().properties().is_empty()
        {
            return false;
        }
        let symbol = self.symbol(name);
        if symbol == 0 || self.symbol(fallback.left()) != symbol {
            return false;
        }
        let declaration = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .value_declaration;
        !declaration.is_nil()
            && matches!(
                declaration.kind(),
                SyntaxKind::FunctionDeclaration | SyntaxKind::ClassDeclaration
            )
    }

    pub(super) fn logical(&mut self, node: Node, op: &str) -> Result<Expr, String> {
        // `(value as string) || fallback`: a type assertion has no runtime
        // effect, so an absent erased value must reach the fallback rather
        // than fail the asserted view's check first.
        let mut asserted = node.left();
        while asserted.kind() == SyntaxKind::ParenthesizedExpression {
            asserted = asserted.expression();
        }
        let erased_assertion = matches!(op, "||" | "??")
            && matches!(
                asserted.kind(),
                SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression
            )
            && self.ty(asserted.expression()).ok() == Some(Type::Dyn);
        let left = if erased_assertion {
            self.expression(asserted.expression())?
        } else {
            self.condition_value(node.left())?
        };
        if op == "||" && self.namespace_merge_fallback(node) {
            return Ok(left);
        }
        if let Expr::BoolLit { value, .. } = left {
            if (op == "&&" && !value) || (op == "||" && value) {
                return Ok(Expr::BoolLit {
                    value,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                });
            }
            if (op == "&&" && value) || (op == "||" && !value) {
                // Folding the condition still selects a JavaScript value.
                // A void call must run once and yield undefined here too.
                let right = self.expression(node.right())?;
                return Ok(self.logical_value(right, node.right()));
            }
        }
        let before = self.var_defined.clone();
        let guard = (op != "??")
            .then(|| self.guarded_vars(node.left(), op == "&&"))
            .flatten();
        if let Some(symbols) = guard {
            self.var_defined.extend(symbols);
        }
        // An empty fallback is never[] on its own. The checked expression
        // supplies its array element contract without evaluating the fallback.
        let right = if op == "??"
            && node.right().kind() == SyntaxKind::ArrayLiteralExpression
            && node.right().elements().is_empty()
            && let Ok(ty @ Type::Array { .. }) = self.ty(node)
        {
            self.expected_expression(node.right(), ty)
        } else if parameter_abi::is_javascript(node)
            && matches!(op, "??" | "||")
            && left.ty() == Type::Dyn
            && node.right().kind() == SyntaxKind::ArrayLiteralExpression
            && !node.right().elements().is_empty()
        {
            // An erased fallback can hold unrelated instances. The contextual
            // element type must not project every row onto the first class.
            self.dynamic_literal(node.right())
        } else {
            self.expression(node.right())
        };
        // The right side may not execute. Only facts true on both paths survive.
        self.var_defined = before.intersection(&self.var_defined).copied().collect();
        let right = right?;
        if op == "&&"
            && !self.contains_namespace(&left.ty())
            && self.contains_namespace(&right.ty())
            && self.logical_boolean_context(node)
        {
            // In a condition, `boolean && nullableNamespace` only needs the
            // truthiness of each operand. Preserve short-circuiting with a
            // boolean IR node instead of materializing the selected namespace
            // value through Dyn (which would discard its descriptor contract).
            // The left side may itself be optional (red-dev's
            // `inv.packageCaches && cachePolicy`).
            let left = self.condition(left, node.left())?;
            let right = self.condition(right, node.right())?;
            return Ok(Expr::Logical {
                op: "&&".into(),
                left: Box::new(left),
                right: Box::new(right),
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        if op == "&&" && right.ty() == Type::Bool {
            if let Type::Union { union_id } = left.ty()
                && self.unions[union_id].arms.contains(&Type::Stats)
                && self.unions[union_id]
                    .arms
                    .iter()
                    .all(|arm| matches!(arm, Type::Stats | Type::Null | Type::Undefined))
                && matches!(
                    node.parent().kind(),
                    SyntaxKind::IfStatement | SyntaxKind::WhileStatement | SyntaxKind::DoStatement
                )
            {
                let condition = self.condition(left, node.left())?;
                return Ok(Expr::Logical {
                    op: "&&".into(),
                    left: Box::new(condition),
                    right: Box::new(right),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                });
            }
            if matches!(left.ty(), Type::Set { .. }) {
                return Ok(Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: left,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(right),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                });
            }
            if let Type::Union { union_id } = left.ty()
                && self.unions[union_id]
                    .arms
                    .iter()
                    .any(|arm| matches!(arm, Type::Set { .. }))
                && self.unions[union_id]
                    .arms
                    .iter()
                    .all(|arm| matches!(arm, Type::Set { .. } | Type::Null | Type::Undefined))
            {
                return self.nullable_set_predicate(node, left, right, union_id);
            }
        }
        if op != "??" && left.ty() == Type::Bool && right.ty() == Type::Bool {
            return Ok(Expr::Logical {
                op: op.into(),
                left: Box::new(left),
                right: Box::new(right),
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        let left = self.logical_value(left, node.left());
        let right = self.logical_value(right, node.right());
        let defined_arm = if op == "??" {
            if let Type::Union { union_id } = left.ty() {
                let arms = self.unions[union_id]
                    .arms
                    .iter()
                    .enumerate()
                    .filter(|(_, ty)| !matches!(ty, Type::Null | Type::Undefined))
                    .collect::<Vec<_>>();
                if let [(tag, ty)] = arms.as_slice() {
                    (*ty == &right.ty()).then_some((union_id, *tag, (*ty).clone()))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let result_type = if let Some((_, _, ty)) = &defined_arm {
            ty.clone()
        } else if left.ty() == right.ty() && !matches!(left.ty(), Type::Null | Type::Undefined) {
            left.ty()
        } else {
            Type::Dyn
        };
        let left = if defined_arm.is_some() {
            left
        } else {
            self.coerce(left, result_type.clone(), node.left())?
        };
        let left_type = left.ty();
        let right = self.coerce(right, result_type.clone(), node.right())?;
        let local = Local {
            id: format!("logical{}", self.locals.len()),
            name: "logical left operand".into(),
            r#type: left_type.clone(),
            mutable: false,
            boxed: false,
        };
        self.locals.push(local.clone());
        let read = || Expr::VarRef {
            local_id: local.id.clone(),
            r#type: left_type.clone(),
            loc: self.loc(node.left()),
        };
        let cond = if op == "??" {
            if let Some((union_id, defined_tag, _)) = defined_arm.as_ref() {
                // Exactly one non-nullish arm means every other valid tag is
                // null or undefined. Test the represented discriminant
                // directly instead of cloning the union into NativeValue just
                // to ask the dynamic runtime whether it is nullish.
                Expr::UnionIsTag {
                    value: Box::new(read()),
                    union_id: format!("u{union_id}"),
                    tag: *defined_tag,
                    negated: true,
                    r#type: Type::Bool,
                    loc: self.loc(node.left()),
                }
            } else {
                Expr::DynTest {
                    value: Box::new(self.coerce(read(), Type::Dyn, node.left())?),
                    test: "nullish".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node.left()),
                }
            }
        } else {
            self.condition(read(), node.left())?
        };
        let retained = if let Some((union_id, tag, ty)) = defined_arm {
            Expr::UnionNarrow {
                union_id: format!("u{union_id}"),
                tag,
                value: Box::new(read()),
                r#type: ty,
                loc: self.loc(node.left()),
            }
        } else {
            read()
        };
        let (then, else_) = if matches!(op, "&&" | "??") {
            (right, retained)
        } else {
            (read(), right)
        };
        Ok(Expr::Sequence {
            stmts: vec![Stmt::VarDecl {
                local_id: local.id,
                init: left,
                loc: self.loc(node.left()),
            }],
            result: Box::new(Expr::Ternary {
                cond: Box::new(cond),
                then: Box::new(then),
                else_: Box::new(else_),
                r#type: result_type.clone(),
                loc: self.loc(node),
            }),
            r#type: result_type,
            loc: self.loc(node),
        })
    }

    fn nullable_set_predicate(
        &mut self,
        node: Node,
        left: Expr,
        right: Expr,
        union_id: usize,
    ) -> Result<Expr, String> {
        // Only nullish left arms can be returned by &&. The owning Set stays
        // in its native layout and never needs to cross an erased value ABI.
        let local = Local {
            id: format!("set_predicate{}", self.locals.len()),
            name: "logical Set receiver".into(),
            r#type: left.ty(),
            mutable: false,
            boxed: false,
        };
        self.locals.push(local.clone());
        let mut result = self.coerce(right, Type::Dyn, node.right())?;
        for (tag, arm) in self.unions[union_id]
            .arms
            .clone()
            .into_iter()
            .enumerate()
            .rev()
        {
            let unit = match arm {
                Type::Null => "null",
                Type::Undefined => "undefined",
                _ => continue,
            };
            result = Expr::Ternary {
                cond: Box::new(Expr::UnionIsTag {
                    value: Box::new(Expr::VarRef {
                        local_id: local.id.clone(),
                        r#type: local.r#type.clone(),
                        loc: self.loc(node.left()),
                    }),
                    union_id: format!("u{union_id}"),
                    tag,
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                }),
                then: Box::new(self.coerce(
                    Expr::UnitLit {
                        unit,
                        r#type: arm,
                        loc: self.loc(node.left()),
                    },
                    Type::Dyn,
                    node.left(),
                )?),
                else_: Box::new(result),
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
        }
        Ok(Expr::Sequence {
            stmts: vec![Stmt::VarDecl {
                local_id: local.id,
                init: left,
                loc: self.loc(node.left()),
            }],
            result: Box::new(result),
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    fn logical_value(&self, value: Expr, node: Node) -> Expr {
        if value.ty() == Type::Caught {
            return Expr::CaughtToDyn {
                value: Box::new(value),
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
        }
        if value.ty() != Type::Void {
            return value;
        }
        Expr::Sequence {
            stmts: vec![Stmt::Expression {
                expr: value,
                loc: self.loc(node),
            }],
            result: Box::new(Expr::DynFrom {
                value: Box::new(Expr::UnitLit {
                    unit: "undefined",
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                }),
                r#type: Type::Dyn,
                loc: self.loc(node),
            }),
            r#type: Type::Dyn,
            loc: self.loc(node),
        }
    }
}
