//! String keys address UTF-16 units; absence remains an owning undefined tag.
use super::*;

impl Lowerer<'_> {
    pub(super) fn string_method_receiver(
        &mut self,
        member: Node,
        receiver: Expr,
    ) -> Result<Expr, String> {
        if receiver.ty() == Type::String {
            return Ok(receiver);
        }
        if receiver.ty() == Type::Dyn {
            let mut checked = self.ty(member.expression()).ok();
            if matches!(checked, Some(Type::Dyn) | None) {
                let checker = self.checker.get_type_at_location(member.expression());
                checked = self.type_id(checker).or(checked);
            }
            if checked.as_ref().is_some_and(|ty| self.string_view(ty)) {
                // A JavaScript local or a standard operation such as
                // JSON.stringify can retain owning dynamic storage while the
                // checker proves a string or string|nullish view. Method
                // lookup itself performs the required brand/nullish check
                // before any arguments are evaluated.
                return self.coerce(receiver, Type::String, member);
            }
        }
        if matches!(receiver.ty(), Type::Union { .. })
            && member.expression().kind() == SyntaxKind::Identifier
        {
            let symbol = self.symbol(member.expression());
            if symbol != 0
                && !self.nested_assignment_symbols.contains(&symbol)
                && (!self.js_absence_parameters.contains(&symbol)
                    || !self.string_view(&receiver.ty()))
                && self.ty(member.expression()).ok() == Some(Type::String)
            {
                // A read-only captured cell can retain its broad owning ABI
                // across suspension even though control flow proves the
                // current value is String. With no nested writer, selecting
                // that exact arm is stable for method lookup and evaluation.
                return self.coerce(receiver, Type::String, member);
            }
        }
        if !self.string_view(&receiver.ty()) {
            let checked = self.checker.get_type_at_location(member.expression());
            let checked = self.checker.type_to_string(checked);
            let arms = match receiver.ty() {
                Type::Union { union_id } => format!("{:?}", self.unions[union_id].arms),
                _ => "n/a".into(),
            };
            return Err(self.refuse(
                member,
                &format!(
                    "standard string methods require a represented string receiver (checker: {checked}; IR: {:?}; arms: {arms})",
                    receiver.ty()
                ),
            ));
        }
        self.ensure_exception_classes(member)?;
        let Type::Union { union_id } = receiver.ty() else {
            unreachable!()
        };
        let arms = self.unions[union_id].arms.clone();
        let mut helper = helpers::Helper::new(
            &format!("string_method_get_{}", member.name().text()),
            vec![receiver.ty()],
            Type::String,
            self.loc(member),
        );
        for (tag, arm) in arms.iter().enumerate() {
            let value = if *arm == Type::String {
                Expr::UnionNarrow {
                    union_id: format!("u{union_id}"),
                    tag,
                    value: Box::new(helper.read(&helper.param(0))),
                    r#type: Type::String,
                    loc: helper.loc(),
                }
            } else {
                // GetValue of the method reference throws before argument
                // evaluation. A type-only non-null assertion cannot remove it.
                let unit = Expr::UnitLit {
                    unit: if *arm == Type::Null {
                        "null"
                    } else {
                        "undefined"
                    },
                    r#type: arm.clone(),
                    loc: helper.loc(),
                };
                let object = self.coerce(unit, Type::Dyn, member)?;
                let key = Expr::StrLit {
                    value: member.name().text().into(),
                    r#type: Type::String,
                    loc: helper.loc(),
                };
                let read = self.dynamic_get(member, object, key);
                self.coerce(read, Type::String, member)?
            };
            let ret = Stmt::Return {
                value: Some(value),
                loc: helper.loc(),
            };
            if tag + 1 == arms.len() {
                helper.function.body.push(ret);
            } else {
                helper.function.body.push(Stmt::If {
                    cond: Expr::UnionIsTag {
                        union_id: format!("u{union_id}"),
                        tag,
                        value: Box::new(helper.read(&helper.param(0))),
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    then: vec![ret],
                    else_: None,
                    loc: helper.loc(),
                });
            }
        }
        Ok(Expr::Call {
            callee: self.install_helper(helper.function),
            args: vec![receiver],
            r#type: Type::String,
            loc: self.loc(member),
        })
    }

    pub(super) fn string_view(&self, ty: &Type) -> bool {
        match ty {
            Type::String => true,
            Type::Union { union_id } => {
                let arms = &self.unions[*union_id].arms;
                arms.contains(&Type::String)
                    && arms
                        .iter()
                        .all(|arm| matches!(arm, Type::String | Type::Null | Type::Undefined))
            }
            _ => false,
        }
    }

    pub(super) fn string_index_type(&mut self, node: Node) -> Result<Type, String> {
        let name = if node.kind() == SyntaxKind::PropertyAccessExpression {
            Some(node.name().text().to_string())
        } else {
            self.literal_property_key(primitives::primitive_source(node.argument_expression()))
        };
        if name.as_deref() == Some("length") {
            return Ok(Type::F64);
        }
        if node.kind() != SyntaxKind::ElementAccessExpression {
            return Err(self.refuse(node, "string members require their native builtin contract"));
        }
        if name.is_some() {
            // Builtin methods and prototypes must retain their callable ABI.
            // Named own string properties consist only of UTF-16 indices/length.
            let supported = self.ty(node).is_ok_and(|ty| {
                !self.native_type_contains(&ty, |arm| {
                    !matches!(
                        arm,
                        Type::String | Type::Undefined | Type::Dyn | Type::Union { .. }
                    )
                })
            });
            if !supported {
                return Err(self.refuse(
                    node,
                    "named string members require their native builtin contract",
                ));
            }
        } else {
            let key = self.ty(primitives::primitive_source(node.argument_expression()))?;
            if key == Type::Symbol && parameter_abi::is_javascript(node) {
                // `input[Symbol.toPrimitive]` (Babel's _toPrimitive) on a
                // string: a symbol-keyed member read through the value.
                return Ok(Type::Dyn);
            }
            if self.native_type_contains(&key, |ty| {
                !matches!(
                    ty,
                    Type::Dyn
                        | Type::F64
                        | Type::Bool
                        | Type::Bigint
                        | Type::Null
                        | Type::Undefined
                        | Type::Union { .. }
                )
            }) {
                return Err(self.refuse(node, "string indexing requires a represented primitive numeric key or a literal property name"));
            }
        }
        self.undefined_storage_type(Type::String, node)
    }

    pub(super) fn string_index(&mut self, node: Node, receiver: Expr) -> Result<Expr, String> {
        let result = self.string_index_type(node)?;
        let key = if node.kind() == SyntaxKind::PropertyAccessExpression {
            Expr::StrLit {
                value: node.name().text().into(),
                r#type: Type::String,
                loc: self.loc(node),
            }
        } else {
            let source = primitives::primitive_source(node.argument_expression());
            let value = self.primitive_operand(source)?;
            if value.ty() == Type::Symbol && parameter_abi::is_javascript(node) {
                let object = self.coerce(receiver, Type::Dyn, node)?;
                return Ok(self.dynamic_get(node, object, value));
            }
            self.string_value(value, source, strings::Context::Template)?
        };
        let object = self.coerce(receiver, Type::Dyn, node)?;
        let value = self.dynamic_get(node, object, key);
        self.ensure_exception_classes(node)?;
        self.coerce(value, result, node)
    }
}
