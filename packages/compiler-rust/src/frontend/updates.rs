//! Read/modify/write references retain their receiver and old owning value.
use super::*;

enum Target {
    Local {
        local: Local,
        symbol: u32,
    },
    Record {
        obj: Expr,
        shape_id: usize,
        field: ir::Field,
    },
    Class {
        obj: Expr,
        class_name: String,
        field: String,
    },
    Dynamic {
        obj: Expr,
        key: Expr,
    },
}

pub(super) fn compound_operator(kind: SyntaxKind) -> Option<&'static str> {
    Some(match kind {
        SyntaxKind::PlusEqualsToken => "+",
        SyntaxKind::MinusEqualsToken => "-",
        SyntaxKind::AsteriskEqualsToken => "*",
        SyntaxKind::SlashEqualsToken => "/",
        SyntaxKind::PercentEqualsToken => "%",
        SyntaxKind::AsteriskAsteriskEqualsToken => "**",
        SyntaxKind::AmpersandEqualsToken => "&",
        SyntaxKind::BarEqualsToken => "|",
        SyntaxKind::CaretEqualsToken => "^",
        SyntaxKind::LessThanLessThanEqualsToken => "<<",
        SyntaxKind::GreaterThanGreaterThanEqualsToken => ">>",
        SyntaxKind::GreaterThanGreaterThanGreaterThanEqualsToken => ">>>",
        _ => return None,
    })
}

impl Lowerer<'_> {
    pub(super) fn guard_property_write(&mut self, node: Node) -> Result<(), String> {
        let member = primitives::primitive_source(node.left());
        // Direct calls to these globals bypass the ordinary property store.
        // A write there would leave later calls using the original function.
        if member.kind() == SyntaxKind::PropertyAccessExpression
            && (self.ambient_console_member(member).is_some()
                || self
                    .json_function_origin(member, &mut HashSet::new())
                    .is_some())
        {
            return Err(self.refuse(
                member,
                "replacing a standard console or JSON method is not ported",
            ));
        }
        self.guard_raw_json_write(node)
    }

    /// Lower an array destructuring assignment while preserving the RHS and
    /// writing the already-declared bindings in source order. Assignment
    /// patterns use ArrayLiteralExpression/SpreadElement nodes rather than
    /// declaration BindingElements in the TypeScript AST.
    pub(super) fn array_assignment_expression(&mut self, node: Node) -> Result<Expr, String> {
        let pattern = primitives::primitive_source(node.left());
        if pattern.kind() != SyntaxKind::ArrayLiteralExpression {
            return Err(self.refuse(node, "array assignment requires an array pattern"));
        }
        let elements = pattern.elements().into_iter().collect::<Vec<_>>();
        for element in &elements {
            if element.kind() == SyntaxKind::OmittedExpression {
                continue;
            }
            let target = if element.kind() == SyntaxKind::SpreadElement {
                element.expression()
            } else {
                *element
            };
            // `[array[i], array[j]] = [array[j], array[i]]` (socks'
            // shuffleArray): element references are also assignment targets.
            let element_target = element.kind() != SyntaxKind::SpreadElement
                && target.kind() == SyntaxKind::ElementAccessExpression
                && !target.flags().intersects(NodeFlags::OPTIONAL_CHAIN);
            if target.kind() != SyntaxKind::Identifier && !element_target {
                return self.destructuring_assignment(node);
            }
        }

        let right = self.expression(node.right())?;
        let result_type = right.ty();
        let mut stmts = Vec::new();
        let result = self.update_temp(right, &mut stmts, node.right());
        let source = self.coerce(result.clone(), Type::Dyn, node.right())?;
        let source_local = self.construction_local(Type::Dyn, false);
        stmts.push(Stmt::VarDecl {
            local_id: source_local.id.clone(),
            init: source,
            loc: self.loc(pattern),
        });
        let has_rest = elements
            .last()
            .is_some_and(|element| element.kind() == SyntaxKind::SpreadElement);
        let items = self.construction_local(Type::Dyn, false);
        stmts.push(Stmt::VarDecl {
            local_id: items.id.clone(),
            init: Expr::DynIterN {
                value: Box::new(self.construction_read(&source_local, pattern)),
                count: elements.len() - usize::from(has_rest),
                message: None,
                r#type: Type::Dyn,
                loc: self.loc(pattern),
            },
            loc: self.loc(pattern),
        });

        for (index, element) in elements.into_iter().enumerate() {
            if element.kind() == SyntaxKind::OmittedExpression {
                continue;
            }
            let target = if element.kind() == SyntaxKind::SpreadElement {
                element.expression()
            } else {
                element
            };
            if target.kind() == SyntaxKind::ElementAccessExpression {
                // The target reference (object, then key) is evaluated before
                // the iterator step supplies its value, then PutValue writes.
                let receiver = self.expression(target.expression())?;
                let receiver = self.update_temp(receiver, &mut stmts, target.expression());
                let key = self.expression(target.argument_expression())?;
                let key = self.update_temp(key, &mut stmts, target.argument_expression());
                let value = self.dynamic_get(
                    element,
                    self.construction_read(&items, element),
                    Expr::StrLit {
                        value: index.to_string(),
                        r#type: Type::String,
                        loc: self.loc(element),
                    },
                );
                if let Type::Array { elem } = receiver.ty() {
                    let index_value = self.coerce(key, Type::F64, target.argument_expression())?;
                    let stored = self.coerce(value, (*elem).clone(), element)?;
                    stmts.push(self.source_array_set(element, receiver, index_value, stored));
                } else {
                    let receiver = self.coerce(receiver, Type::Dyn, target.expression())?;
                    let key = self.coerce(key, Type::Dyn, target.argument_expression())?;
                    stmts.push(self.checked_dynamic_property_set(element, receiver, key, value)?);
                }
                continue;
            }
            let symbol = self.symbol(target);
            let local = self.binding(target)?;
            if !local.mutable
                || local.r#type == Type::Caught
                || self.caught_aliases.contains_key(&symbol)
            {
                return Err(
                    self.refuse(target, "array assignment requires mutable native bindings")
                );
            }
            let target_type = self
                .var_types
                .get(&symbol)
                .cloned()
                .unwrap_or_else(|| local.r#type.clone());
            let value = if element.kind() == SyntaxKind::SpreadElement {
                let rest_type = if matches!(target_type, Type::Array { .. }) {
                    target_type.clone()
                } else if matches!(result_type, Type::Array { .. }) {
                    result_type.clone()
                } else {
                    Type::Array {
                        elem: Box::new(Type::Dyn),
                    }
                };
                self.sequence_array_rest(
                    self.construction_read(&source_local, element),
                    index,
                    element,
                    rest_type,
                )?
            } else {
                self.dynamic_get(
                    element,
                    self.construction_read(&items, element),
                    Expr::StrLit {
                        value: index.to_string(),
                        r#type: Type::String,
                        loc: self.loc(element),
                    },
                )
            };
            let selected = self.coerce(value, target_type, element)?;
            let stored = self.coerce(selected, local.r#type.clone(), element)?;
            if self.var_types.contains_key(&symbol) {
                self.var_assignment_fact(symbol, &stored);
            }
            stmts.push(Stmt::Assign {
                local_id: local.id,
                value: stored,
                initializes_global: false,
                loc: self.loc(element),
            });
        }
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: result_type,
            loc: self.loc(node),
        })
    }

    /// Lower an object destructuring assignment as an ordered sequence of
    /// property reads and writes while retaining the original RHS value.
    /// Assignment patterns are represented by ObjectLiteralExpression nodes
    /// in the TypeScript AST (unlike declaration binding patterns).
    pub(super) fn object_assignment_expression(&mut self, node: Node) -> Result<Expr, String> {
        let pattern = primitives::primitive_source(node.left());
        if pattern.kind() != SyntaxKind::ObjectLiteralExpression {
            return Err(self.refuse(node, "object assignment requires an object pattern"));
        }
        let properties = pattern.properties().into_iter().collect::<Vec<_>>();
        for property in &properties {
            if !matches!(
                property.kind(),
                SyntaxKind::ShorthandPropertyAssignment | SyntaxKind::PropertyAssignment
            ) || (property.kind() == SyntaxKind::ShorthandPropertyAssignment
                && !property.object_assignment_initializer().is_nil())
            {
                return self.destructuring_assignment(node);
            }
            let target = if property.kind() == SyntaxKind::ShorthandPropertyAssignment {
                property.name()
            } else {
                property.initializer()
            };
            if target.kind() != SyntaxKind::Identifier
                || self.data_property_name(property.name()).is_none()
            {
                return self.destructuring_assignment(node);
            }
        }

        let right = self.expression(node.right())?;
        let result_type = right.ty();
        let mut stmts = Vec::new();
        let result = self.update_temp(right, &mut stmts, node.right());
        // Use the dynamic object protocol for the read. It preserves class
        // identity/getters and gives records and dictionaries the same JS
        // property semantics without inventing checker-only record layouts.
        let source = self.coerce(result.clone(), Type::Dyn, node.right())?;
        // Check the saved RHS before any property read, including for `{} = rhs`.
        self.ensure_exception_classes(pattern)?;
        stmts.push(self.destructurable(source.clone(), pattern));
        for property in properties {
            let target = if property.kind() == SyntaxKind::ShorthandPropertyAssignment {
                property.name()
            } else {
                property.initializer()
            };
            let key = self.data_property_name(property.name()).unwrap();
            let value = self.dynamic_get(
                property,
                source.clone(),
                Expr::StrLit {
                    value: key,
                    r#type: Type::String,
                    loc: self.loc(property),
                },
            );
            let symbol = self.symbol(target);
            let local = self.binding(target)?;
            if !local.mutable
                || local.r#type == Type::Caught
                || self.caught_aliases.contains_key(&symbol)
            {
                return Err(
                    self.refuse(target, "object assignment requires mutable native bindings")
                );
            }
            let target_type = self
                .var_types
                .get(&symbol)
                .cloned()
                .unwrap_or_else(|| local.r#type.clone());
            let selected = self.coerce(value, target_type, property)?;
            let stored = self.coerce(selected, local.r#type.clone(), property)?;
            if self.var_types.contains_key(&symbol) {
                self.var_assignment_fact(symbol, &stored);
            }
            stmts.push(Stmt::Assign {
                local_id: local.id,
                value: stored,
                initializes_global: false,
                loc: self.loc(property),
            });
        }
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: result_type,
            loc: self.loc(node),
        })
    }

    // The local and class-field paths use string_value for the RHS. It
    // handles both UTF-8 Buffer text and comma-joined typed array elements,
    // including strings and bytes arriving as different arms of a union.
    fn string_assignment_operand(&self, ty: &Type) -> bool {
        !self.native_type_contains(ty, |ty| {
            !matches!(
                ty,
                Type::String
                    | Type::Bytes { .. }
                    | Type::Bigint
                    | Type::F64
                    | Type::Bool
                    | Type::Null
                    | Type::Undefined
                    | Type::Void
                    | Type::Dyn
                    | Type::Union { .. }
            )
        })
    }

    pub(super) fn compound_numeric_operand(
        &mut self,
        value: Expr,
        node: Node,
    ) -> Result<Expr, String> {
        let Type::Union { union_id } = value.ty() else {
            return Ok(value);
        };
        let target = self.ty(node)?;
        if !matches!(target, Type::F64 | Type::Bigint) {
            return Ok(value);
        }
        let arms = &self.unions[union_id].arms;
        if arms.contains(&target)
            && arms
                .iter()
                .all(|arm| *arm == target || *arm == Type::Undefined)
        {
            // Planned optional fields keep their owning union ABI. A
            // TypeScript flow fact such as `field !== undefined` can still
            // select the numeric arm for this read; make that selection an
            // explicit checked IR operation before applying +=.
            return self.coerce(value, target, node);
        }
        Ok(value)
    }

    pub(super) fn nullish_assignment_expression(&mut self, node: Node) -> Result<Expr, String> {
        let operand = primitives::primitive_source(node.left());
        if operand.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(operand);
            let local = self.binding(operand)?;
            if !local.mutable
                || local.r#type == Type::Caught
                || self.caught_aliases.contains_key(&symbol)
            {
                return Err(self.refuse(
                    operand,
                    "nullish assignment requires a mutable native binding",
                ));
            }
            if local.r#type == Type::Dyn {
                let local_id = local.id.clone();
                let loc = self.loc(node);
                let operand_loc = self.loc(operand);
                let read = || Expr::VarRef {
                    local_id: local_id.clone(),
                    r#type: Type::Dyn,
                    loc: operand_loc.clone(),
                };
                let mut assigned = Vec::new();
                let right = self.expected_expression(node.right(), Type::Dyn)?;
                let right = self.update_temp(right, &mut assigned, node.right());
                assigned.push(Stmt::Assign {
                    local_id: local_id.clone(),
                    value: right.clone(),
                    initializes_global: false,
                    loc: self.loc(operand),
                });
                return Ok(Expr::Ternary {
                    cond: Box::new(Expr::DynTest {
                        value: Box::new(read()),
                        test: "nullish".into(),
                        negated: false,
                        r#type: Type::Bool,
                        loc: self.loc(operand),
                    }),
                    then: Box::new(Expr::Sequence {
                        stmts: assigned,
                        result: Box::new(right),
                        r#type: Type::Dyn,
                        loc: self.loc(node.right()),
                    }),
                    else_: Box::new(read()),
                    r#type: Type::Dyn,
                    loc,
                });
            }
            let Type::Union { union_id } = local.r#type else {
                return Err(self.refuse(
                    operand,
                    "local nullish assignment requires a represented nullable union",
                ));
            };
            let arms = self.unions[union_id].arms.clone();
            let present = arms
                .iter()
                .enumerate()
                .filter(|(_, arm)| !matches!(arm, Type::Null | Type::Undefined | Type::Void))
                .collect::<Vec<_>>();
            let [(present_tag, present_type)] = present.as_slice() else {
                return Err(self.refuse(
                    operand,
                    "local nullish assignment requires one represented value arm",
                ));
            };
            if !arms.iter().all(|arm| {
                matches!(arm, Type::Null | Type::Undefined | Type::Void) || arm == *present_type
            }) {
                return Err(self.refuse(
                    operand,
                    "local nullish assignment has unsupported non-null union arms",
                ));
            }
            let local_id = local.id.clone();
            let local_type = local.r#type.clone();
            let operand_loc = self.loc(operand);
            let read = || Expr::VarRef {
                local_id: local_id.clone(),
                r#type: local_type.clone(),
                loc: operand_loc.clone(),
            };
            let mut nullish = None;
            for (tag, arm) in arms.iter().enumerate() {
                if !matches!(arm, Type::Null | Type::Undefined | Type::Void) {
                    continue;
                }
                let tagged = Expr::UnionIsTag {
                    union_id: format!("u{union_id}"),
                    tag,
                    value: Box::new(read()),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(operand),
                };
                nullish = Some(if let Some(previous) = nullish {
                    Expr::Logical {
                        op: "||".into(),
                        left: Box::new(previous),
                        right: Box::new(tagged),
                        r#type: Type::Bool,
                        loc: self.loc(operand),
                    }
                } else {
                    tagged
                });
            }
            let right = self.expected_expression(node.right(), (*present_type).clone())?;
            let mut assigned = Vec::new();
            let right = self.update_temp(right, &mut assigned, node.right());
            let stored = self.coerce(right.clone(), local_type.clone(), node.right())?;
            assigned.push(Stmt::Assign {
                local_id: local_id.clone(),
                value: stored,
                initializes_global: false,
                loc: self.loc(operand),
            });
            let result_type = (*present_type).clone();
            return Ok(Expr::Ternary {
                cond: Box::new(nullish.expect("nullable union has a unit arm")),
                then: Box::new(Expr::Sequence {
                    stmts: assigned,
                    result: Box::new(right),
                    r#type: result_type.clone(),
                    loc: self.loc(node.right()),
                }),
                else_: Box::new(Expr::UnionNarrow {
                    union_id: format!("u{union_id}"),
                    tag: *present_tag,
                    value: Box::new(read()),
                    r#type: result_type.clone(),
                    loc: self.loc(operand),
                }),
                r#type: result_type,
                loc: self.loc(node),
            });
        }
        if !matches!(
            operand.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) || operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            || (operand.kind() == SyntaxKind::PropertyAccessExpression
                && operand.name().kind() == SyntaxKind::PrivateIdentifier)
        {
            return Err(self.refuse(
                node,
                "nullish assignment currently requires a public dynamic property",
            ));
        }
        self.short_circuit_property_assignment(node, operand)
    }

    fn short_circuit_property_assignment(
        &mut self,
        node: Node,
        operand: Node,
    ) -> Result<Expr, String> {
        let receiver = self.expression(operand.expression())?;
        let receiver = self.live_member_receiver(operand.expression(), receiver);
        let receiver = self.coerce(receiver, Type::Dyn, operand.expression())?;
        let (key, key_node) = if operand.kind() == SyntaxKind::PropertyAccessExpression {
            (
                Expr::StrLit {
                    value: operand.name().text().into(),
                    r#type: Type::String,
                    loc: self.loc(operand.name()),
                },
                operand.name(),
            )
        } else {
            let source = operand.argument_expression();
            let key = self.expression(source)?;
            (self.coerce(key, Type::Dyn, source)?, source)
        };
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, operand.expression());
        let key = self.update_temp(key, &mut stmts, key_node);
        let old = self.dynamic_get(node, receiver.clone(), key.clone());
        let old = self.update_temp(old, &mut stmts, node);

        // The RHS is built now but remains inside the selected sequence branch,
        // so its runtime effects stay lazy exactly as required by ??=.
        let right = self.expected_expression(node.right(), Type::Dyn)?;
        let mut assigned = Vec::new();
        let right = self.update_temp(right, &mut assigned, node.right());
        assigned.push(self.checked_dynamic_property_set(node, receiver, key, right.clone())?);
        let assign = match node.operator_token().kind() {
            SyntaxKind::QuestionQuestionEqualsToken => Expr::DynTest {
                value: Box::new(old.clone()),
                test: "nullish".into(),
                negated: false,
                r#type: Type::Bool,
                loc: self.loc(node.left()),
            },
            SyntaxKind::BarBarEqualsToken | SyntaxKind::AmpersandAmpersandEqualsToken => {
                self.condition(old.clone(), operand)?
            }
            _ => unreachable!(),
        };
        let write = Expr::Sequence {
            stmts: assigned,
            result: Box::new(right),
            r#type: Type::Dyn,
            loc: self.loc(node.right()),
        };
        let (then, else_) = if node.operator_token().kind() == SyntaxKind::BarBarEqualsToken {
            (old, write)
        } else {
            (write, old)
        };
        let selected = Expr::Ternary {
            cond: Box::new(assign),
            then: Box::new(then),
            else_: Box::new(else_),
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(selected),
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    fn compound_class_assignment(&mut self, node: Node, op: &str) -> Result<Option<Expr>, String> {
        let operand = primitives::primitive_source(node.left());
        if !matches!(
            operand.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) || operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            || (operand.kind() == SyntaxKind::PropertyAccessExpression
                && operand.name().kind() == SyntaxKind::PrivateIdentifier)
        {
            return Ok(None);
        }
        let object = self.expression(operand.expression())?;
        let object = self.live_member_receiver(operand.expression(), object);
        let ordinary_record_view = matches!(object.ty(), Type::Record { shape_id }
            if !self.records[shape_id].tuple
                && !self.enum_shape(shape_id)
                && !self.callables.contains_key(&shape_id));
        if object.ty() == Type::Dyn
            || (parameter_abi::is_javascript(node)
                && (matches!(object.ty(), Type::Caught | Type::Union { .. })
                    || matches!(object.ty(), Type::Object { class_name }
                        if ir::builtin_error_class(&class_name))))
            || ordinary_record_view
            || (operand.kind() == SyntaxKind::ElementAccessExpression
                && matches!(object.ty(), Type::Record { .. } | Type::Object { .. }))
        {
            let loc = self.loc(node);
            let mut stmts = Vec::new();
            let object = self.update_temp(object, &mut stmts, operand);
            let object = if ordinary_record_view {
                Expr::LibCall {
                    r#fn: "record.mutableDynView".into(),
                    args: vec![object],
                    r#type: Type::Dyn,
                    loc: self.loc(operand),
                }
            } else {
                self.coerce(object, Type::Dyn, operand)?
            };
            let key = if operand.kind() == SyntaxKind::PropertyAccessExpression {
                Expr::StrLit {
                    value: operand.name().text().into(),
                    r#type: Type::String,
                    loc: self.loc(operand),
                }
            } else {
                let source = operand.argument_expression();
                let key = self.expression(source)?;
                let key = self.coerce(key, Type::Dyn, source)?;
                self.update_temp(key, &mut stmts, source)
            };
            let old = self.dynamic_get(node, object.clone(), key.clone());
            let old = self.update_temp(old, &mut stmts, node);
            let right = self.primitive_operand(node.right())?;
            if !self.numeric_operand_domain(&right.ty()) && right.ty() != Type::Void {
                return Err(self.refuse(
                    node,
                    "dynamic compound property RHS requires a represented primitive",
                ));
            }
            let right = self.primitive_capture(right, node.right())?;
            let right = self.update_temp(right, &mut stmts, node);
            let value = self.numeric_binary(old, right, op, node)?;
            let result_type = value.ty();
            let value = self.update_temp(value, &mut stmts, node);
            let stored = self.coerce(value.clone(), Type::Dyn, node)?;
            stmts.push(self.checked_dynamic_property_set(node, object, key, stored)?);
            return Ok(Some(Expr::Sequence {
                stmts,
                result: Box::new(value),
                r#type: result_type,
                loc,
            }));
        }
        let Type::Object { class_name } = object.ty() else {
            return Ok(None);
        };
        let field = operand.name().text().to_string();
        let storage = self
            .ensure_contract_field(&class_name, &field, operand)?
            .ok_or_else(|| self.refuse(operand, "compound class field is not represented"))?;
        let selected = self.ty(operand).ok().and_then(|selected| {
            let Type::Union { union_id } = &storage else {
                return None;
            };
            let arms = &self.unions[*union_id].arms;
            (matches!(selected, Type::F64 | Type::Bigint | Type::String)
                && arms.contains(&selected)
                && arms
                    .iter()
                    .all(|arm| *arm == selected || matches!(arm, Type::Null | Type::Undefined)))
            .then_some(selected)
        });
        let operation = selected.unwrap_or_else(|| storage.clone());
        let string = storage == Type::String
            || matches!(storage, Type::Union { union_id }
            if self.unions[union_id].arms.contains(&Type::String)
                && self.unions[union_id].arms.iter().all(|arm| {
                    matches!(arm, Type::String | Type::Null | Type::Undefined)
                }));
        let numeric = |ty: &Type| {
            matches!(ty, Type::F64 | Type::Bigint | Type::Dyn)
                || matches!(ty, Type::Union { union_id } if self.unions[*union_id].arms.iter().any(|arm| matches!(arm, Type::F64 | Type::Bigint)) && self.unions[*union_id].arms.iter().all(|arm| matches!(arm, Type::F64 | Type::Bigint | Type::Undefined)))
        };
        if !(numeric(&operation) || op == "+" && string) {
            return Err(self.refuse(
                node,
                "compound class assignment requires numeric, erased primitive, or string += storage",
            ));
        }
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let object = self.update_temp(object, &mut stmts, operand);
        let old = self.update_temp(
            Expr::FieldGet {
                obj: Box::new(object.clone()),
                class_name: class_name.clone(),
                field: field.clone(),
                r#type: storage.clone(),
                loc: loc.clone(),
            },
            &mut stmts,
            node,
        );
        let old = if operation != storage && !string {
            self.coerce(old, operation.clone(), operand)?
        } else {
            old
        };
        let right = self.primitive_operand(node.right())?;
        let right = self.compound_numeric_operand(right, node.right())?;
        let right = if !string
            && matches!(right.ty(), Type::Union { .. })
            && !self.numeric_operand_domain(&right.ty())
            && parameter_abi::is_javascript(node)
        {
            // `flags |= rule[1]` over a `[string | RegExp, number]` tuple in
            // JavaScript (ssh2's getCompatFlags): the element converts with
            // ToNumeric at runtime, and the result is checked back into the
            // numeric slot.
            self.coerce(right, Type::Dyn, node.right())?
        } else {
            right
        };
        let right_numeric = self.numeric_operand_domain(&right.ty()) || right.ty() == Type::Void;
        let right_stringable = self.string_assignment_operand(&right.ty());
        if (string && !right_stringable) || (!string && !right_numeric) {
            return Err(self.refuse(node, "compound class operand domain is not ported"));
        }
        let right = self.primitive_capture(right, node.right())?;
        let right = if string {
            self.string_value(right, node.right(), strings::Context::Template)?
        } else if storage == Type::F64
            && right.ty() == Type::Dyn
            && self.ty(node.right()).ok() == Some(Type::F64)
        {
            // A destructured field from an erased JavaScript record can keep
            // its numeric checker view even though the owning record crosses
            // NativeValue. Check that projection before `+=`; this excludes
            // string concatenation without trusting the erased payload.
            self.coerce(right, Type::F64, node.right())?
        } else {
            right
        };
        let right = self.update_temp(right, &mut stmts, node);
        // An erased operand is added with full JavaScript `+` semantics and the
        // result is checked into the numeric field; only statically stringy
        // operands are refused up front.
        if op == "+"
            && operation != Type::Dyn
            && !string
            && right.ty() != Type::Dyn
            && self.numeric_domain(&right.ty(), true) & 4 != 0
        {
            return Err(self.refuse(
                node,
                "compound += operand may change numeric class storage to string",
            ));
        }
        let value = if string {
            let old = self.string_value(old, operand, strings::Context::Template)?;
            self.string_concat(old, right, node)
        } else if old.ty() == Type::F64 && right.ty() == Type::F64 {
            Expr::Bin {
                op: op.into(),
                left: Box::new(old),
                right: Box::new(right),
                r#type: Type::F64,
                loc: loc.clone(),
            }
        } else {
            self.numeric_binary(old, right, op, node)?
        };
        let result_type = value.ty();
        let value = self.update_temp(value, &mut stmts, node);
        let stored = self.coerce(value.clone(), storage, node)?;
        stmts.push(Stmt::FieldSet {
            obj: object,
            class_name,
            field,
            value: stored,
            loc: loc.clone(),
        });
        Ok(Some(Expr::Sequence {
            stmts,
            result: Box::new(value),
            r#type: result_type,
            loc,
        }))
    }

    /// Evaluate the reference once, then the RHS, then perform the write.
    /// The assignment expression returns the original RHS value, not a readback.
    pub(super) fn dynamic_element_assignment_expression(
        &mut self,
        node: Node,
    ) -> Result<Expr, String> {
        self.guard_raw_json_write(node)?;
        let member = primitives::primitive_source(node.left());
        if member.kind() != SyntaxKind::ElementAccessExpression
            || !member.question_dot_token().is_nil()
        {
            return Err(self.refuse(
                node,
                "assignment expression requires a native property reference",
            ));
        }
        let receiver = self.expression(member.expression())?;
        let receiver = self.live_member_receiver(member.expression(), receiver);
        if matches!(receiver.ty(), Type::Bytes { .. }) {
            // `d[i] = a[i] = 0` on typed arrays (tweetnacl field elements).
            return self.bytes_assignment_value(node, receiver, None);
        }
        // A symbol-keyed write names an own property of the array, not an
        // element, so JavaScript takes the ordinary property path below.
        let symbol_key = parameter_abi::is_javascript(node)
            && self.ty(member.argument_expression()).ok() == Some(Type::Symbol);
        if let Type::Array { elem } = receiver.ty()
            && !symbol_key
        {
            let storage = (*elem).clone();
            let loc = self.loc(node);
            let mut stmts = Vec::new();
            let receiver = self.update_temp(receiver, &mut stmts, member.expression());
            let index = self.expected_expression(member.argument_expression(), Type::F64)?;
            let index = self.update_temp(index, &mut stmts, member.argument_expression());
            let value = self.expected_expression(node.right(), storage.clone())?;
            let result_type = value.ty();
            let result = self.update_temp(value, &mut stmts, node.right());
            let stored = self.coerce(result.clone(), storage, node.right())?;
            stmts.push(self.source_array_set(node, receiver, index, stored));
            return Ok(Expr::Sequence {
                stmts,
                result: Box::new(result),
                r#type: result_type,
                loc,
            });
        }
        let receiver = match receiver.ty() {
            Type::Dyn => receiver,
            Type::Record { shape_id }
                if !self.records[shape_id].tuple
                    && !self.enum_shape(shape_id)
                    && !self.callables.contains_key(&shape_id) =>
            {
                // Ordinary records and their erased view share the same
                // property store. A computed assignment can therefore update
                // an existing field or create an expando without copying the
                // object; subsequent typed reads validate the live slot.
                self.coerce(receiver, Type::Dyn, member.expression())?
            }
            // Class instances keep their identity and symbol store when
            // erased. Computed writes use the ordinary dynamic setter.
            Type::Object { .. } | Type::Classval { .. } if parameter_abi::is_javascript(node) => {
                self.coerce(receiver, Type::Dyn, member.expression())?
            }
            Type::Array { .. } if symbol_key => {
                self.coerce(receiver, Type::Dyn, member.expression())?
            }
            // The erased handle shares storage with an array or an ordinary
            // record. Preserve the same exclusions as for a direct record.
            Type::Union { union_id }
                if self.unions[union_id].arms.iter().all(|arm| match arm {
                    Type::Array { .. }
                    | Type::Bytes { .. }
                    | Type::Undefined
                    | Type::Null
                    | Type::Dyn => true,
                    Type::Record { shape_id } => {
                        !self.records[*shape_id].tuple
                            && !self.enum_shape(*shape_id)
                            && !self.callables.contains_key(shape_id)
                    }
                    _ => false,
                }) =>
            {
                self.coerce(receiver, Type::Dyn, member.expression())?
            }
            other => {
                return Err(self.refuse(
                    member,
                    &format!("computed assignment expressions require an erased or ordinary record receiver (got {other:?})"),
                ));
            }
        };
        let key = self.expression(member.argument_expression())?;
        let key = self.coerce(key, Type::Dyn, member.argument_expression())?;
        let value = self.expected_expression(node.right(), Type::Dyn)?;
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, member);
        let key = self.update_temp(key, &mut stmts, member);
        let result = self.update_temp(value, &mut stmts, node);
        stmts.push(self.checked_dynamic_property_set(node, receiver, key, result.clone())?);
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    pub(super) fn logical_assignment_expression(&mut self, node: Node) -> Result<Expr, String> {
        let operand = primitives::primitive_source(node.left());
        if matches!(
            operand.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) && !operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            && (operand.kind() != SyntaxKind::PropertyAccessExpression
                || operand.name().kind() != SyntaxKind::PrivateIdentifier)
        {
            return self.short_circuit_property_assignment(node, operand);
        }
        if operand.kind() != SyntaxKind::Identifier {
            return Err(self.refuse(
                node,
                "logical assignment currently requires a mutable local binding",
            ));
        }
        let symbol = self.symbol(operand);
        let local = self.binding(operand)?;
        if !local.mutable
            || local.r#type == Type::Caught
            || self.caught_aliases.contains_key(&symbol)
        {
            return Err(self.refuse(
                operand,
                "logical assignment requires a mutable native binding",
            ));
        }

        // Read the owning cell for the condition. The RHS and write live in
        // only one ternary arm, preserving JavaScript short-circuiting.
        let read = Expr::VarRef {
            local_id: local.id.clone(),
            r#type: local.r#type.clone(),
            loc: self.loc(operand),
        };
        let cond = self.condition(read.clone(), operand)?;
        let target = self
            .var_types
            .get(&symbol)
            .cloned()
            .unwrap_or_else(|| local.r#type.clone());
        let value = self.expected_expression(node.right(), target)?;
        let result_type = value.ty();
        let mut assigned = Vec::new();
        let result = self.update_temp(value, &mut assigned, node.right());
        let stored = self.coerce(result.clone(), local.r#type.clone(), node.right())?;
        if self.var_types.contains_key(&symbol) {
            self.var_assignment_fact(symbol, &stored);
        }
        assigned.push(Stmt::Assign {
            local_id: local.id,
            value: stored,
            initializes_global: false,
            loc: self.loc(operand),
        });
        let assignment = Expr::Sequence {
            stmts: assigned,
            result: Box::new(result),
            r#type: result_type.clone(),
            loc: self.loc(node.right()),
        };
        let retained = self.coerce(read, result_type.clone(), operand)?;
        let (then, else_) = match node.operator_token().kind() {
            SyntaxKind::BarBarEqualsToken => (retained, assignment),
            SyntaxKind::AmpersandAmpersandEqualsToken => (assignment, retained),
            _ => unreachable!("logical assignment dispatch validates the operator"),
        };
        Ok(Expr::Ternary {
            cond: Box::new(cond),
            then: Box::new(then),
            else_: Box::new(else_),
            r#type: result_type,
            loc: self.loc(node),
        })
    }

    pub(super) fn local_assignment_expression(&mut self, node: Node) -> Result<Expr, String> {
        let operand = primitives::primitive_source(node.left());
        if operand.kind() != SyntaxKind::Identifier {
            return Err(self.refuse(
                node,
                "assignment expression requires a mutable local binding",
            ));
        }
        let symbol = self.symbol(operand);
        if self.enum_type(operand).is_some() || self.native_namespaces.contains_key(&symbol) {
            return Err(self.refuse(node, "namespace assignment expressions are not ported"));
        }
        let local = self.binding(operand)?;
        if !local.mutable
            || local.r#type == Type::Caught
            || self.caught_aliases.contains_key(&symbol)
        {
            return Err(self.refuse(
                node,
                "assignment expression requires a mutable native binding",
            ));
        }
        let target = self
            .var_types
            .get(&symbol)
            .cloned()
            .unwrap_or_else(|| local.r#type.clone());
        let value = self.expected_expression(node.right(), target)?;
        let result_type = value.ty();
        let mut stmts = Vec::new();
        let result = self.update_temp(value, &mut stmts, node);
        let stored = self.coerce(result.clone(), local.r#type.clone(), node)?;
        if self.var_types.contains_key(&symbol) {
            self.var_assignment_fact(symbol, &stored);
        }
        stmts.push(Stmt::Assign {
            local_id: local.id,
            value: stored,
            initializes_global: false,
            loc: self.loc(node),
        });
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: result_type,
            loc: self.loc(node),
        })
    }

    /// Property assignment used as a value preserves JavaScript evaluation
    /// order and returns the assigned RHS without reading the property back.
    pub(super) fn property_assignment_expression(&mut self, node: Node) -> Result<Expr, String> {
        self.guard_property_write(node)?;
        let member = primitives::primitive_source(node.left());
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !member.question_dot_token().is_nil()
        {
            return Err(self.refuse(
                node,
                "assignment expression requires a native property reference",
            ));
        }
        let receiver = self.expression(member.expression())?;
        let receiver = self.live_member_receiver(member.expression(), receiver);
        let name = member.name().text().to_string();
        if name == "__proto__" {
            return Err(self.refuse(member, "ordinary prototype writes are not ported"));
        }
        // `(__.prototype = b.prototype, new __())` in TypeScript's ES5
        // `__extends`: a JavaScript function object's own property store,
        // `prototype` included, is written through the function value.
        let receiver = if parameter_abi::is_javascript(node)
            && (matches!(receiver.ty(), Type::Func { .. })
                || matches!(receiver.ty(), Type::Object { class_name }
                        if ir::builtin_error_class(&class_name)))
        {
            self.coerce(receiver, Type::Dyn, member.expression())?
        } else {
            receiver
        };
        let mut stmts = Vec::new();
        // `(_a = result.schema).default ?? (_a.default = ...)` (zod's compiled
        // to-json-schema): a JavaScript receiver held in a union slot is written
        // as the live object it holds; nullish values throw Node's TypeError.
        let receiver = if parameter_abi::is_javascript(node)
            && !matches!(
                receiver.ty(),
                Type::Record { .. } | Type::Object { .. } | Type::Dyn | Type::Regex
            ) {
            self.coerce(receiver, Type::Dyn, member)?
        } else {
            receiver
        };
        let receiver = self.update_temp(receiver, &mut stmts, member);
        if receiver.ty() == Type::Regex && name == "lastIndex" {
            // `last = pattern.lastIndex = n` (Recker's HTML parser): store
            // through the RegExp intrinsic; the expression yields `n` itself.
            let loc = self.loc(node);
            let value = self.expected_expression(node.right(), Type::F64)?;
            let value = self.update_temp(value, &mut stmts, node.right());
            stmts.push(Stmt::Expression {
                expr: Expr::RegexIntrinsic {
                    method: "setLastIndex".into(),
                    receiver: Box::new(receiver),
                    args: vec![value.clone()],
                    r#type: Type::F64,
                    loc: loc.clone(),
                },
                loc: loc.clone(),
            });
            return Ok(Expr::Sequence {
                stmts,
                result: Box::new(value),
                r#type: Type::F64,
                loc,
            });
        }
        enum Write {
            Record { shape_id: usize, field: String },
            Object { class_name: String, field: String },
            Dynamic { key: Expr },
        }
        let (target, write) = match receiver.ty() {
            Type::Record { shape_id } => {
                let field = self.records[shape_id]
                    .fields
                    .iter()
                    .find(|field| field.name == name)
                    .cloned();
                if let Some(field) = field {
                    let field_name = field.name.clone();
                    (
                        field.r#type,
                        Write::Record {
                            shape_id,
                            field: field_name,
                        },
                    )
                } else if !self.records[shape_id].tuple
                    && !self.enum_shape(shape_id)
                    && !self.callables.contains_key(&shape_id)
                {
                    (
                        Type::Dyn,
                        Write::Dynamic {
                            key: Expr::StrLit {
                                value: name.clone(),
                                r#type: Type::String,
                                loc: self.loc(member),
                            },
                        },
                    )
                } else {
                    return Err(self.refuse(member, "unknown native record field"));
                }
            }
            Type::Object { ref class_name }
                if self.classes.stream_slot(class_name, &name)
                    && self.field_type(class_name, &name).is_none() =>
            {
                (
                    Type::Dyn,
                    Write::Dynamic {
                        key: Expr::StrLit {
                            value: name.clone(),
                            r#type: Type::String,
                            loc: self.loc(member),
                        },
                    },
                )
            }
            Type::Object { ref class_name } => {
                let target =
                    if let Some(target) = self.ensure_contract_field(class_name, &name, member)? {
                        target
                    } else {
                        self.ensure_dynamic_class_field(class_name, &name, member)?
                    };
                (
                    target,
                    Write::Object {
                        class_name: class_name.clone(),
                        field: name.clone(),
                    },
                )
            }
            Type::Dyn => {
                let key = Expr::StrLit {
                    value: name,
                    r#type: Type::String,
                    loc: self.loc(member),
                };
                (Type::Dyn, Write::Dynamic { key })
            }
            _ => {
                return Err(
                    self.refuse(member, "assignment expression requires an object receiver")
                );
            }
        };
        let value = self.expected_expression(node.right(), target)?;
        let result_type = value.ty();
        let result = self.update_temp(value, &mut stmts, node);
        let write = match write {
            Write::Record { shape_id, field } => Stmt::RecordSet {
                obj: receiver,
                shape_id: format!("r{shape_id}"),
                field,
                value: result.clone(),
                loc: self.loc(node),
            },
            Write::Object { class_name, field } => Stmt::FieldSet {
                obj: receiver,
                class_name,
                field,
                value: result.clone(),
                loc: self.loc(node),
            },
            Write::Dynamic { key } => {
                let receiver = self.coerce(receiver, Type::Dyn, member)?;
                self.checked_dynamic_property_set(node, receiver, key, result.clone())?
            }
        };
        stmts.push(write);
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: result_type,
            loc: self.loc(node),
        })
    }

    pub(super) fn compound_assignment(&mut self, node: Node, op: &str) -> Result<Expr, String> {
        if let Some(value) = self.array_compound_assignment(node, op)? {
            return Ok(value);
        }
        if let Some(value) = self.bytes_assignment(node, Some(op))? {
            return Ok(value);
        }
        if let Some(value) = self.record_compound_assignment(node, op)? {
            return Ok(value);
        }
        if let Some(value) = self.compound_class_assignment(node, op)? {
            return Ok(value);
        }
        if let Some(value) = self.dynamic_element_compound_assignment(node, op)? {
            return Ok(value);
        }
        if let Some(value) = self.private_compound_assignment(node, op)? {
            return Ok(value);
        }
        if let Some(value) = self.regex_compound_assignment(node, op)? {
            return Ok(value);
        }
        let operand = primitives::primitive_source(node.left());
        if operand.kind() != SyntaxKind::Identifier {
            return Err(self.refuse(node, "compound assignment requires a mutable native binding; property references are not ported"));
        }
        let symbol = self.symbol(operand);
        if self.enum_type(operand).is_some() || self.native_namespaces.contains_key(&symbol) {
            return Err(self.refuse(node, "compound namespace assignments are not ported"));
        }
        let local = self.binding(operand)?;
        let storage = local.r#type.clone();
        let numeric = |ty: &Type| {
            matches!(ty, Type::F64 | Type::Bigint | Type::Dyn)
                || matches!(ty, Type::Union { union_id } if self.unions[*union_id].arms.iter().any(|arm| matches!(arm, Type::F64 | Type::Bigint)) && self.unions[*union_id].arms.iter().all(|arm| matches!(arm, Type::F64 | Type::Bigint | Type::Undefined)))
        };
        let string = storage == Type::String
            || matches!(storage, Type::Union { union_id } if self.unions[union_id].arms.contains(&Type::String) && self.unions[union_id].arms.iter().all(|arm| matches!(arm, Type::String | Type::Undefined)));
        // A JS binding can hold both text and a buffer array. Keep the old
        // tag for addition and validate the result against its owning union.
        let mixed_add = op == "+"
            && !string
            && parameter_abi::is_javascript(node)
            && matches!(storage, Type::Union { union_id }
                if self.unions[union_id].arms.contains(&Type::String));
        if !local.mutable || !(numeric(&storage) || op == "+" && string || mixed_add) {
            return Err(self.refuse(node, &format!("compound assignment requires mutable numeric, erased primitive, or string += storage: {storage:?}, mutable={}", local.mutable)));
        }
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        // GetValue of the left reference precedes every RHS effect. Keep the
        // actual owning tag, including undefined after a captured-slot write.
        let old = self.update_temp(
            Expr::VarRef {
                local_id: local.id.clone(),
                r#type: storage.clone(),
                loc: loc.clone(),
            },
            &mut stmts,
            node,
        );
        let old = if mixed_add {
            self.coerce(old, Type::Dyn, operand)?
        } else {
            old
        };
        let right = self.primitive_operand(node.right())?;
        let right = self.compound_numeric_operand(right, node.right())?;
        let right = if !string
            && matches!(right.ty(), Type::Union { .. })
            && !self.numeric_operand_domain(&right.ty())
            && parameter_abi::is_javascript(node)
        {
            // `flags |= rule[1]` over a `[string | RegExp, number]` tuple in
            // JavaScript (ssh2's getCompatFlags): the element converts with
            // ToNumeric at runtime, and the result is checked back into the
            // numeric slot.
            self.coerce(right, Type::Dyn, node.right())?
        } else {
            right
        };
        let right_numeric = self.numeric_operand_domain(&right.ty()) || right.ty() == Type::Void;
        let right_stringable = self.string_assignment_operand(&right.ty());
        if (string && !right_stringable) || (!string && !right_numeric) {
            return Err(self.refuse(
                node,
                &format!(
                    "compound operand domain is not ported; numeric bindings require primitives and string += requires string: storage={storage:?}, right={:?}",
                    right.ty()
                ),
            ));
        }
        let right = self.primitive_capture(right, node.right())?;
        let right = if string {
            self.string_value(right, node.right(), strings::Context::Template)?
        } else if storage == Type::F64
            && right.ty() == Type::Dyn
            && self.ty(node.right()).ok() == Some(Type::F64)
        {
            // A destructured field from an erased JavaScript record can keep
            // its numeric checker view even though the owning record crosses
            // NativeValue. Check that projection before `+=`; this excludes
            // string concatenation without trusting the erased payload.
            self.coerce(right, Type::F64, node.right())?
        } else {
            right
        };
        let right = self.update_temp(right, &mut stmts, node);
        // Conversions belong after RHS GetValue. Typed numeric += cannot
        // publish a string into its already allocated storage contract.
        // `totalSize += 4 + entry.buffer.length` (ssh2's kex.js) and
        // `received += chunk.length` over an `any` chunk: an erased right
        // operand adds dynamically and the result is narrowed back into the
        // numeric slot with a checked conversion, so a string result fails
        // loudly instead of being stored as a number.
        let number_slot = storage == Type::F64
            || matches!(storage, Type::Union { union_id }
                if self.unions[union_id].arms.contains(&Type::F64)
                    && self.unions[union_id].arms.iter().all(|t| matches!(t, Type::F64 | Type::Undefined)));
        let checked_dynamic_add = op == "+" && number_slot && right.ty() == Type::Dyn;
        if op == "+"
            && storage != Type::Dyn
            && !string
            && !mixed_add
            && !checked_dynamic_add
            && self.numeric_domain(&right.ty(), true) & 4 != 0
        {
            let checked = self.ty(node.right()).ok();
            return Err(self.refuse(
                node,
                &format!(
                    "compound += operand may change numeric storage to string: storage={storage:?}, right={:?}, checker={checked:?}",
                    right.ty()
                ),
            ));
        }
        let value = if string {
            let old = self.string_value(old, operand, strings::Context::Template)?;
            self.string_concat(old, right, node)
        } else if old.ty() == Type::F64 && right.ty() == Type::F64 {
            Expr::Bin {
                op: op.into(),
                left: Box::new(old),
                right: Box::new(right),
                r#type: Type::F64,
                loc: loc.clone(),
            }
        } else {
            self.numeric_binary(old, right, op, node)?
        };
        let result_type = value.ty();
        let value = self.update_temp(value, &mut stmts, node);
        if storage == Type::Bigint && op == ">>>" {
            // ToNumeric retains this left BigInt. Every RHS domain throws,
            // so there is no successful Number payload to store in the cell.
            return Ok(Expr::Sequence {
                stmts,
                result: Box::new(value),
                r#type: result_type,
                loc,
            });
        }
        let stored = self.coerce(value.clone(), storage, node)?;
        if self.var_types.contains_key(&symbol) {
            self.var_assignment_fact(symbol, &stored);
        }
        stmts.push(Stmt::Assign {
            local_id: local.id,
            initializes_global: false,
            value: stored,
            loc: loc.clone(),
        });
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(value),
            r#type: result_type,
            loc,
        })
    }

    /// `g[i] &= 0x1fff` on an erased receiver (tweetnacl's typed arrays held
    /// in JavaScript locals): GetValue of the element, then the RHS, then
    /// the operator and the write, with receiver and key evaluated once.
    fn dynamic_element_compound_assignment(
        &mut self,
        node: Node,
        op: &str,
    ) -> Result<Option<Expr>, String> {
        let member = primitives::primitive_source(node.left());
        if member.kind() == SyntaxKind::PropertyAccessExpression
            && !member.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            && member.name().kind() != SyntaxKind::PrivateIdentifier
        {
            // `data._pos += 4`: an ordinary own property of a typed array
            // object (or of an erased value), read and written dynamically.
            let receiver = self.expression(member.expression())?;
            let receiver = self.live_member_receiver(member.expression(), receiver);
            if !matches!(receiver.ty(), Type::Bytes { .. } | Type::Dyn) {
                return Ok(None);
            }
            let key = Expr::DynFrom {
                value: Box::new(Expr::StrLit {
                    value: member.name().text().to_string(),
                    r#type: Type::String,
                    loc: self.loc(member.name()),
                }),
                r#type: Type::Dyn,
                loc: self.loc(member.name()),
            };
            let receiver = self.coerce(receiver, Type::Dyn, member.expression())?;
            return self
                .dynamic_compound_update(node, op, member, receiver, key)
                .map(Some);
        }
        if member.kind() != SyntaxKind::ElementAccessExpression
            || !member.question_dot_token().is_nil()
        {
            return Ok(None);
        }
        let receiver = self.expression(member.expression())?;
        let receiver = self.live_member_receiver(member.expression(), receiver);
        let receiver = match receiver.ty() {
            // `var g = new Uint16Array(10)`: the binding's planned storage hid
            // the typed array from bytes_assignment; the lowered value is one.
            Type::Bytes { .. } => {
                return self
                    .bytes_assignment_value(node, receiver, Some(op))
                    .map(Some);
            }
            Type::Dyn => receiver,
            Type::Record { shape_id }
                if !self.records[shape_id].tuple
                    && !self.enum_shape(shape_id)
                    && !self.callables.contains_key(&shape_id) =>
            {
                self.coerce(receiver, Type::Dyn, member.expression())?
            }
            Type::Union { .. } => self.coerce(receiver, Type::Dyn, member.expression())?,
            _ => {
                return Err(self.refuse(
                    node,
                    "compound assignment requires a mutable native binding; property references are not ported",
                ));
            }
        };
        let key = self.expression(member.argument_expression())?;
        let key = self.coerce(key, Type::Dyn, member.argument_expression())?;
        self.dynamic_compound_update(node, op, member, receiver, key)
            .map(Some)
    }

    /// Receiver and key evaluated once, then read, RHS, operator and write.
    pub(super) fn dynamic_compound_update(
        &mut self,
        node: Node,
        op: &str,
        member: Node,
        receiver: Expr,
        key: Expr,
    ) -> Result<Expr, String> {
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, member.expression());
        let key = self.update_temp(key, &mut stmts, member);
        let old = self.dynamic_get(member, receiver.clone(), key.clone());
        let old = self.update_temp(old, &mut stmts, member);
        let right = self.primitive_operand(node.right())?;
        let right = self.compound_numeric_operand(right, node.right())?;
        let right = self.primitive_capture(right, node.right())?;
        let right = self.update_temp(right, &mut stmts, node.right());
        let value = self.numeric_binary(old, right, op, node)?;
        let result_type = value.ty();
        let value = self.update_temp(value, &mut stmts, node);
        let stored = self.coerce(value.clone(), Type::Dyn, node)?;
        stmts.push(self.checked_dynamic_property_set(node, receiver, key, stored)?);
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(value),
            r#type: result_type,
            loc,
        })
    }

    fn record_compound_assignment(&mut self, node: Node, op: &str) -> Result<Option<Expr>, String> {
        let operand = primitives::primitive_source(node.left());
        if operand.kind() != SyntaxKind::PropertyAccessExpression
            || operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            || operand.name().kind() == SyntaxKind::PrivateIdentifier
        {
            return Ok(None);
        }
        let receiver = self.expression(operand.expression())?;
        let receiver = self.live_member_receiver(operand.expression(), receiver);
        let (shape_id, nullable) = match receiver.ty() {
            Type::Record { shape_id } => (shape_id, None),
            _ => match self.nullable_record(&receiver.ty()) {
                Some((union_id, tag, shape_id)) => (shape_id, Some((union_id, tag))),
                None => return Ok(None),
            },
        };
        let field = self.records[shape_id]
            .fields
            .iter()
            .find(|field| field.name == operand.name().text())
            .cloned();
        let Some(field) = field else {
            return Ok(None);
        };
        let storage = field.r#type.clone();
        let numeric = matches!(storage, Type::F64 | Type::Bigint | Type::Dyn);
        let string = storage == Type::String && op == "+";
        if !numeric && !string {
            return Err(self.refuse(
                node,
                "record compound assignment requires a numeric field or string += field",
            ));
        }
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, operand.expression());
        let write_receiver = if let Some((union_id, tag)) = nullable {
            Expr::UnionNarrow {
                union_id: format!("u{union_id}"),
                tag,
                value: Box::new(receiver.clone()),
                r#type: Type::Record { shape_id },
                loc: loc.clone(),
            }
        } else {
            receiver.clone()
        };
        let old = if nullable.is_some() {
            self.nullable_record_get(operand, receiver.clone())?
        } else {
            Expr::RecordGet {
                obj: Box::new(receiver.clone()),
                shape_id: format!("r{shape_id}"),
                field: field.name.clone(),
                r#type: storage.clone(),
                loc: loc.clone(),
            }
        };
        let old = self.update_temp(old, &mut stmts, operand);
        let right = self.primitive_operand(node.right())?;
        let right = self.compound_numeric_operand(right, node.right())?;
        if (string && !matches!(right.ty(), Type::String | Type::Dyn))
            || (!string && !self.numeric_operand_domain(&right.ty()))
        {
            return Err(self.refuse(
                node,
                "record compound assignment operand domain is not ported",
            ));
        }
        let right = self.primitive_capture(right, node.right())?;
        let right = if string && right.ty() == Type::Dyn {
            self.coerce(right, Type::String, node.right())?
        } else {
            right
        };
        let right = self.update_temp(right, &mut stmts, node.right());
        let value = if string {
            self.string_concat(old, right, node)
        } else if old.ty() == Type::F64 && right.ty() == Type::F64 {
            Expr::Bin {
                op: op.into(),
                left: Box::new(old),
                right: Box::new(right),
                r#type: Type::F64,
                loc: loc.clone(),
            }
        } else {
            self.numeric_binary(old, right, op, node)?
        };
        let result_type = value.ty();
        let value = self.update_temp(value, &mut stmts, node);
        let stored = self.coerce(value.clone(), storage, node)?;
        stmts.push(Stmt::RecordSet {
            obj: write_receiver,
            shape_id: format!("r{shape_id}"),
            field: field.name,
            value: stored,
            loc: loc.clone(),
        });
        Ok(Some(Expr::Sequence {
            stmts,
            result: Box::new(value),
            r#type: result_type,
            loc,
        }))
    }

    /// `indexStack[0]++` (css-select's findOne): receiver and index evaluated
    /// once, ToNumber of the element, the +/-1 write, and the postfix (old) or
    /// prefix (new) result, as `a[i] += 1` does for numeric and erased arrays.
    fn array_update(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let operand = primitives::primitive_source(node.operand());
        if operand.kind() != SyntaxKind::ElementAccessExpression
            || operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
        {
            return Ok(None);
        }
        let receiver_node = operand.expression();
        let mut probe = self.diagnostic_fork();
        // The result is a number, so any element storage with a number arm
        // (`[1, 'x']` as `Array<number | string>`) can hold it.
        let represented = probe.expression(receiver_node).is_ok_and(|value| {
            matches!(value.ty(), Type::Array { ref elem } if match elem.as_ref() {
                Type::F64 | Type::Dyn => true,
                Type::Union { union_id } => probe.unions[*union_id].arms.contains(&Type::F64),
                _ => false,
            })
        });
        if !represented {
            return Ok(None);
        }
        let receiver = self.expression(receiver_node)?;
        let Type::Array { elem } = receiver.ty() else {
            return Ok(None);
        };
        let storage = (*elem).clone();
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, receiver_node);
        let index = self.expected_expression(operand.argument_expression(), Type::F64)?;
        let index = self.update_temp(index, &mut stmts, operand.argument_expression());
        // An index past the end reads undefined (ToNumber gives NaN) and the
        // write extends the array, so read through the property path.
        let dynamic_receiver = self.coerce(receiver.clone(), Type::Dyn, receiver_node)?;
        let key = Expr::ToString {
            operand: Box::new(index.clone()),
            r#type: Type::String,
            loc: loc.clone(),
        };
        let old = self.dynamic_get(operand, dynamic_receiver, key);
        let old = self.primitive_number(old, node)?;
        let old = self.update_temp(old, &mut stmts, operand);
        let new = Expr::Bin {
            op: if node.operator() == SyntaxKind::PlusPlusToken {
                "+"
            } else {
                "-"
            }
            .into(),
            left: Box::new(old.clone()),
            right: Box::new(Expr::NumLit {
                value: 1.0,
                spelling: None,
                r#type: Type::F64,
                loc: loc.clone(),
            }),
            r#type: Type::F64,
            loc: loc.clone(),
        };
        let new = self.update_temp(new, &mut stmts, node);
        let stored = self.coerce(new.clone(), storage, node)?;
        stmts.push(self.source_array_set(node, receiver, index, stored));
        Ok(Some(Expr::Sequence {
            stmts,
            result: Box::new(if node.kind() == SyntaxKind::PostfixUnaryExpression {
                old
            } else {
                new
            }),
            r#type: Type::F64,
            loc,
        }))
    }

    fn array_compound_assignment(&mut self, node: Node, op: &str) -> Result<Option<Expr>, String> {
        let operand = primitives::primitive_source(node.left());
        if operand.kind() != SyntaxKind::ElementAccessExpression
            || operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
        {
            return Ok(None);
        }
        let receiver_node = operand.expression();
        let symbol = if receiver_node.kind() == SyntaxKind::Identifier {
            self.symbol(receiver_node)
        } else {
            0
        };
        let receiver_type = self
            .bindings
            .get(&symbol)
            .or_else(|| self.module_bindings.get(&symbol))
            .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
            .map(|local| local.r#type.clone())
            .or_else(|| self.ty(receiver_node).ok());
        let represented_array = receiver_type.as_ref().is_some_and(|ty| self.array_view(ty))
            || matches!(receiver_type, Some(Type::Dyn)) && {
                let mut probe = self.diagnostic_fork();
                probe
                    .expression(receiver_node)
                    .is_ok_and(|value| probe.array_view(&value.ty()))
            };
        if !represented_array {
            return Ok(None);
        }
        let receiver = self.expression(receiver_node)?;
        let Type::Array { elem } = receiver.ty() else {
            return Ok(None);
        };
        let storage = (*elem).clone();
        let string = storage == Type::String && op == "+";
        // `buffers[0] += chunk` in JavaScript where the array mixes a string
        // accumulator with other values: the element keeps its live tag
        // through the operator and is written back into the union.
        let erased = parameter_abi::is_javascript(node) && matches!(storage, Type::Union { .. });
        if !matches!(storage, Type::F64 | Type::Dyn) && !string && !erased {
            return Err(self.refuse(
                node,
                &format!(
                    "indexed compound assignment currently requires a native numeric, erased, or string += array: storage={storage:?}"
                ),
            ));
        }

        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, operand.expression());
        let index = self.expected_expression(operand.argument_expression(), Type::F64)?;
        let index = self.update_temp(index, &mut stmts, operand.argument_expression());
        // GetValue precedes every effect in the right-hand side, while the
        // captured receiver and index are reused by PutValue afterwards.
        let old = Expr::ArrayGet {
            arr: Box::new(receiver.clone()),
            index: Box::new(index.clone()),
            r#type: storage.clone(),
            loc: loc.clone(),
        };
        let old = if storage == Type::F64 {
            self.coerce(old, Type::F64, operand)?
        } else if erased {
            self.coerce(old, Type::Dyn, operand)?
        } else {
            old
        };
        let old = self.update_temp(old, &mut stmts, operand);
        let right = self.primitive_operand(node.right())?;
        let right = self.compound_numeric_operand(right, node.right())?;
        let right_stringable = !self.native_type_contains(&right.ty(), |ty| {
            !matches!(
                ty,
                Type::String
                    | Type::Bigint
                    | Type::F64
                    | Type::Bool
                    | Type::Null
                    | Type::Undefined
                    | Type::Void
                    | Type::Dyn
                    | Type::Union { .. }
            )
        });
        if string && !right_stringable || !string && !self.numeric_operand_domain(&right.ty()) {
            return Err(self.refuse(
                node,
                "array compound assignment requires a compatible primitive right operand",
            ));
        }
        let right = self.primitive_capture(right, node.right())?;
        let right = if string {
            self.string_value(right, node.right(), strings::Context::Template)?
        } else {
            right
        };
        let right = self.update_temp(right, &mut stmts, node.right());
        let result = if string {
            self.string_concat(old, right, node)
        } else if old.ty() == Type::F64 && right.ty() == Type::F64 {
            Expr::Bin {
                op: op.into(),
                left: Box::new(old),
                right: Box::new(right),
                r#type: Type::F64,
                loc: loc.clone(),
            }
        } else {
            self.numeric_binary(old, right, op, node)?
        };
        let result_type = result.ty();
        let result = self.update_temp(result, &mut stmts, node);
        let stored = self.coerce(result.clone(), storage, node)?;
        stmts.push(self.source_array_set(node, receiver, index, stored));
        Ok(Some(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: result_type,
            loc,
        }))
    }

    pub(super) fn update_expression(&mut self, node: Node) -> Result<Expr, String> {
        if let Some(value) = self.array_update(node)? {
            return Ok(value);
        }
        let operand = primitives::primitive_source(node.operand());
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let (target, value, storage) = match operand.kind() {
            SyntaxKind::Identifier => {
                let symbol = self.symbol(operand);
                if self.enum_type(operand).is_some() || self.native_namespaces.contains_key(&symbol)
                {
                    return Err(self.refuse(node, "namespace updates are not ported"));
                }
                let local = self.binding(operand)?;
                if !local.mutable || local.r#type == Type::Caught {
                    return Err(
                        self.refuse(node, "update requires a mutable native numeric binding")
                    );
                }
                // Read the actual cell, including undefined after a callback
                // or backedge, rather than the checker's flow projection.
                let value = Expr::VarRef {
                    local_id: local.id.clone(),
                    r#type: local.r#type.clone(),
                    loc: loc.clone(),
                };
                let storage = local.r#type.clone();
                (Target::Local { local, symbol }, value, storage)
            }
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression => {
                if operand.kind() == SyntaxKind::PropertyAccessExpression
                    && operand.name().kind() == SyntaxKind::PrivateIdentifier
                    && !operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
                {
                    return self.private_update(node, operand);
                }
                if operand.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
                    || (operand.kind() == SyntaxKind::PropertyAccessExpression
                        && operand.name().kind() == SyntaxKind::PrivateIdentifier)
                {
                    return Err(self.refuse(
                        node,
                        "optional and private update references are not ported",
                    ));
                }
                if operand.kind() == SyntaxKind::ElementAccessExpression
                    && self
                        .class_symbol_key(operand.argument_expression())
                        .is_some()
                {
                    let obj = self.expression(operand.expression())?;
                    if !matches!(
                        obj.ty(),
                        Type::Object { .. } | Type::Dyn | Type::Union { .. }
                    ) {
                        return Err(self.refuse(
                            node,
                            "computed symbol updates require a represented class instance or dynamic object",
                        ));
                    }
                    let obj = self.coerce(obj, Type::Dyn, operand.expression())?;
                    let obj = self.update_temp(obj, &mut stmts, operand.expression());
                    let key = self.expression(operand.argument_expression())?;
                    let key = self.update_temp(key, &mut stmts, operand.argument_expression());
                    let value = Expr::DynKeyGet {
                        value: Box::new(obj.clone()),
                        key: Box::new(key.clone()),
                        r#type: Type::Dyn,
                        loc: self.loc(operand),
                    };
                    (Target::Dynamic { obj, key }, value, Type::Dyn)
                } else {
                    let literal_name = if operand.kind() == SyntaxKind::PropertyAccessExpression {
                        Some(operand.name().text().to_string())
                    } else {
                        self.literal_property_key(operand.argument_expression())
                    };
                    let mut obj = self.expression(operand.expression())?;
                    let computed_erasable = literal_name.is_none()
                        && match obj.ty() {
                            Type::Union { .. } => true,
                            Type::Record { shape_id } => {
                                !self.records[shape_id].tuple
                                    && !self.enum_shape(shape_id)
                                    && !self.callables.contains_key(&shape_id)
                            }
                            _ => false,
                        };
                    let byte_element = match obj.ty() {
                        Type::Object { class_name }
                            if operand.kind() == SyntaxKind::ElementAccessExpression =>
                        {
                            self.byte_subclass_element(&class_name, operand.argument_expression())
                        }
                        _ => false,
                    };
                    if (matches!(obj.ty(), Type::Dyn | Type::Bytes { .. })
                        || computed_erasable
                        || byte_element)
                        && operand.kind() == SyntaxKind::ElementAccessExpression
                    {
                        // `++iv[11]` / `buf[i]--` on an erased or typed-array
                        // receiver (ssh2's ivIncrement): receiver, then key,
                        // each evaluated once; the element write wraps.
                        let obj = self.coerce(obj, Type::Dyn, operand.expression())?;
                        let obj = self.update_temp(obj, &mut stmts, operand.expression());
                        let key = match &literal_name {
                            Some(name) => Expr::StrLit {
                                value: name.clone(),
                                r#type: Type::String,
                                loc: self.loc(operand.argument_expression()),
                            },
                            None => {
                                let key = self.expression(operand.argument_expression())?;
                                let key =
                                    self.coerce(key, Type::Dyn, operand.argument_expression())?;
                                self.update_temp(key, &mut stmts, operand.argument_expression())
                            }
                        };
                        let value = self.dynamic_get(node, obj.clone(), key.clone());
                        let value = self.update_temp(value, &mut stmts, operand);
                        return self.finish_dynamic_update(node, stmts, obj, key, value);
                    }
                    let name = literal_name.ok_or_else(|| {
                        self.refuse(node, "closed record updates require a literal property key")
                    })?;
                    if operand.expression().kind() == SyntaxKind::NonNullExpression
                        && self.nullable_record(&obj.ty()).is_none()
                        && let Type::Union { union_id } = obj.ty()
                    {
                        let present = self.unions[union_id]
                            .arms
                            .iter()
                            .enumerate()
                            .filter(|(_, arm)| {
                                !matches!(arm, Type::Null | Type::Undefined | Type::Void)
                            })
                            .map(|(tag, arm)| (tag, arm.clone()))
                            .collect::<Vec<_>>();
                        if let [(tag, target)] = present.as_slice()
                            && self.unions[union_id].arms.iter().all(|arm| {
                                arm == target
                                    || matches!(arm, Type::Null | Type::Undefined | Type::Void)
                            })
                        {
                            obj = Expr::UnionNarrow {
                                union_id: format!("u{union_id}"),
                                tag: *tag,
                                value: Box::new(obj),
                                r#type: target.clone(),
                                loc: self.loc(operand.expression()),
                            };
                        }
                    }
                    // `static getNextId() { return this.nextId++; }` (grpc-js's
                    // BackoffTimeout): a JavaScript class value keeps its
                    // static data in the constructor's own property store.
                    let expando = matches!(obj.ty(), Type::Record { shape_id }
                        if !self.enum_shape(shape_id) && !self.callables.contains_key(&shape_id)
                            && !self.records[shape_id].fields.iter().any(|f| f.name == name));
                    let obj = if (matches!(obj.ty(), Type::Classval { .. }) || expando)
                        && parameter_abi::is_javascript(node)
                        && operand.kind() == SyntaxKind::PropertyAccessExpression
                    {
                        self.coerce(obj, Type::Dyn, operand.expression())?
                    } else {
                        obj
                    };
                    // `this.totalSocketCount++` in a subclass of a native
                    // class: its state has no field in the class layout.
                    let obj = if let Type::Object { class_name } = obj.ty()
                        && operand.kind() == SyntaxKind::PropertyAccessExpression
                        && self
                            .ensure_contract_field(&class_name, &name, operand)?
                            .is_none()
                        && self.classes.native_heritage(&class_name)
                    {
                        self.coerce(obj, Type::Dyn, operand.expression())?
                    } else {
                        obj
                    };
                    if obj.ty() == Type::Dyn
                        && operand.kind() == SyntaxKind::PropertyAccessExpression
                    {
                        let obj = self.update_temp(obj, &mut stmts, operand.expression());
                        let key = Expr::StrLit {
                            value: name,
                            r#type: Type::String,
                            loc: self.loc(operand),
                        };
                        let value = self.dynamic_get(node, obj.clone(), key.clone());
                        (Target::Dynamic { obj, key }, value, Type::Dyn)
                    } else if let Type::Object { class_name } = obj.ty() {
                        if operand.kind() != SyntaxKind::PropertyAccessExpression {
                            return Err(self
                                .refuse(node, "computed class update references are not ported"));
                        }
                        let storage = self
                            .ensure_contract_field(&class_name, &name, operand)?
                            .ok_or_else(|| {
                                self.refuse(operand, "class update field is not represented")
                            })?;
                        let obj = self.update_temp(obj, &mut stmts, node);
                        let value = Expr::FieldGet {
                            obj: Box::new(obj.clone()),
                            class_name: class_name.clone(),
                            field: name.clone(),
                            r#type: storage.clone(),
                            loc: loc.clone(),
                        };
                        (
                            Target::Class {
                                obj,
                                class_name,
                                field: name,
                            },
                            value,
                            storage,
                        )
                    } else {
                        let nullable = self.nullable_record(&obj.ty());
                        let shape_id = match (obj.ty(), nullable) {
                            (Type::Record { shape_id }, _) | (_, Some((_, _, shape_id))) => shape_id,
                            (other, _) => return Err(self.refuse(
                                node,
                                &format!(
                                    "update reference requires a closed native record or represented class field; indexed containers are not ported; found {other:?}"
                                ),
                            )),
                        };
                        if self.enum_shape(shape_id)
                            || self.callables.contains_key(&shape_id)
                            || self.records[shape_id].index_value.is_some()
                            || name == "__proto__"
                        {
                            return Err(self.refuse(
                                node,
                                "update requires an ordinary closed record data field",
                            ));
                        }
                        let field = self.records[shape_id]
                            .fields
                            .iter()
                            .find(|f| f.name == name)
                            .cloned()
                            .ok_or_else(|| self.refuse(node, "unknown native update field"))?;
                        // GetValue and PutValue use the same owning receiver even if
                        // evaluating it mutates another source binding.
                        let obj = self.update_temp(obj, &mut stmts, node);
                        let (obj, value) = if let Some((union_id, tag, _)) = nullable {
                            // An indexed read can still be absent. Check it before
                            // ToNumeric, then write through the same captured handle.
                            let value =
                                self.nullable_record_get_named(operand, obj.clone(), &name)?;
                            let receiver = Expr::UnionNarrow {
                                union_id: format!("u{union_id}"),
                                tag,
                                value: Box::new(obj),
                                r#type: Type::Record { shape_id },
                                loc: loc.clone(),
                            };
                            (receiver, value)
                        } else {
                            let value = Expr::RecordGet {
                                obj: Box::new(obj.clone()),
                                shape_id: format!("r{shape_id}"),
                                field: name,
                                r#type: field.r#type.clone(),
                                loc: loc.clone(),
                            };
                            (obj, value)
                        };
                        let storage = field.r#type.clone();
                        (
                            Target::Record {
                                obj,
                                shape_id,
                                field,
                            },
                            value,
                            storage,
                        )
                    }
                }
            }
            _ => return Err(self.refuse(node, "update operand has no native writable reference")),
        };
        // Numeric cells can retain an undefined tag after hoisting or a call.
        // Other source domains also require flow invalidation for subsequent
        // reads, so do not admit them just because conversion can produce f64.
        let flow_number = storage == Type::Dyn && self.ty(node).is_ok_and(|ty| ty == Type::F64);
        let numeric = flow_number
            || storage == Type::F64
            || matches!(&storage, Type::Union { union_id } if self.unions[*union_id].arms.contains(&Type::F64) && self.unions[*union_id].arms.iter().all(|arm| matches!(arm, Type::F64 | Type::Undefined)));
        let bigint = storage == Type::Bigint;
        // Erased JavaScript storage can hold either kind of number.
        let erased = storage == Type::Dyn
            && parameter_abi::is_javascript(node)
            && self.ty(operand).ok() != Some(Type::F64);
        let mixed = erased
            || matches!(&storage, Type::Union { union_id }
            if self.unions[*union_id].arms.contains(&Type::Bigint)
            && self.unions[*union_id].arms.contains(&Type::F64)
            && self.unions[*union_id].arms.iter().all(|arm| matches!(arm, Type::F64 | Type::Bigint | Type::Undefined)));
        if !numeric && !mixed && !bigint {
            let storage = match &storage {
                Type::Union { union_id } => {
                    format!("union u{union_id} {:?}", self.unions[*union_id].arms)
                }
                storage => format!("{storage:?}"),
            };
            return Err(self.refuse(node, &format!("updates require number or undefined-capable numeric storage; found {storage}; other ToNumeric domains are not ported")));
        }
        let (old, new) = if bigint {
            let old = self.update_temp(value, &mut stmts, node);
            let one = self.bigint_unit(node);
            let op = if node.operator() == SyntaxKind::PlusPlusToken {
                "+"
            } else {
                "-"
            };
            let new = self.numeric_binary_at(old.clone(), one, op, node, [operand; 2])?;
            (old, new)
        } else if mixed {
            self.mixed_update(node, value, &mut stmts)?
        } else {
            let old = self.primitive_number(value, node)?;
            let old = self.update_temp(old, &mut stmts, node);
            let new = Expr::Bin {
                op: if node.operator() == SyntaxKind::PlusPlusToken {
                    "+"
                } else {
                    "-"
                }
                .into(),
                left: Box::new(old.clone()),
                right: Box::new(Expr::NumLit {
                    value: 1.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: loc.clone(),
                }),
                r#type: Type::F64,
                loc: loc.clone(),
            };
            (old, new)
        };
        let result_type = new.ty();
        let new = self.update_temp(new, &mut stmts, node);
        let stored = self.coerce(new.clone(), storage, node)?;
        let write = match target {
            Target::Local { local, symbol } => {
                if self.var_types.contains_key(&symbol) {
                    self.var_assignment_fact(symbol, &stored);
                }
                Stmt::Assign {
                    local_id: local.id,
                    initializes_global: false,
                    value: stored,
                    loc: loc.clone(),
                }
            }
            Target::Record {
                obj,
                shape_id,
                field,
            } => Stmt::RecordSet {
                obj,
                shape_id: format!("r{shape_id}"),
                field: field.name,
                value: stored,
                loc: loc.clone(),
            },
            Target::Class {
                obj,
                class_name,
                field,
            } => Stmt::FieldSet {
                obj,
                class_name,
                field,
                value: stored,
                loc: loc.clone(),
            },
            Target::Dynamic { obj, key } => {
                self.checked_dynamic_property_set(node, obj, key, stored)?
            }
        };
        stmts.push(write);
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(if node.kind() == SyntaxKind::PostfixUnaryExpression {
                old
            } else {
                new
            }),
            r#type: result_type,
            loc,
        })
    }

    /// `++`/`--` on a value whose numeric kind is known when it runs.
    fn mixed_update(
        &mut self,
        node: Node,
        value: Expr,
        stmts: &mut Vec<Stmt>,
    ) -> Result<(Expr, Expr), String> {
        let loc = self.loc(node);
        let operand = node.operand();
        // Keep the live numeric tag through the read, update and write.
        // The old value of an undefined cell is NaN, even for postfix.
        let raw = self.coerce(value, Type::Dyn, node)?;
        let converted = self.numeric_primitive(raw, node)?;
        let converted = self.update_temp(converted, stmts, node);
        let ty = self
            .intern_union(vec![Type::F64, Type::Bigint])
            .expect("number and bigint are distinct");
        let old = self.coerce(converted.clone(), ty.clone(), node)?;
        let old = self.update_temp(old, stmts, node);
        let one = self.bigint_unit(node);
        let unit = Expr::Ternary {
            cond: Box::new(Expr::DynTest {
                value: Box::new(converted),
                test: "bigint".into(),
                negated: false,
                r#type: Type::Bool,
                loc: loc.clone(),
            }),
            then: Box::new(self.coerce(one, ty.clone(), node)?),
            else_: Box::new(self.coerce(
                Expr::NumLit {
                    value: 1.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: loc.clone(),
                },
                ty.clone(),
                node,
            )?),
            r#type: ty,
            loc: loc.clone(),
        };
        let op = if node.operator() == SyntaxKind::PlusPlusToken {
            "+"
        } else {
            "-"
        };
        let new = self.numeric_binary_at(old.clone(), unit, op, node, [operand; 2])?;
        Ok((old, new))
    }

    fn bigint_unit(&self, node: Node) -> Expr {
        self.bigint_operation(
            "bigint.parse",
            vec![Expr::StrLit {
                value: "1".into(),
                r#type: Type::String,
                loc: self.loc(node),
            }],
            node,
        )
    }

    /// The numeric tail of `++x[k]` / `x[k]--` for an erased receiver:
    /// ToNumber of the read value, the +/-1 result, the dynamic write, and the
    /// prefix/postfix result.
    pub(super) fn finish_dynamic_update(
        &mut self,
        node: Node,
        mut stmts: Vec<Stmt>,
        obj: Expr,
        key: Expr,
        value: Expr,
    ) -> Result<Expr, String> {
        let loc = self.loc(node);
        if parameter_abi::is_javascript(node) && self.ty(node.operand()).ok() != Some(Type::F64) {
            let (old, new) = self.mixed_update(node, value, &mut stmts)?;
            let new = self.update_temp(new, &mut stmts, node);
            let stored = self.coerce(new.clone(), Type::Dyn, node)?;
            stmts.push(self.checked_dynamic_property_set(node, obj, key, stored)?);
            let result = if node.kind() == SyntaxKind::PostfixUnaryExpression {
                old
            } else {
                new
            };
            return Ok(Expr::Sequence {
                stmts,
                result: Box::new(self.coerce(result, Type::Dyn, node)?),
                r#type: Type::Dyn,
                loc,
            });
        }
        let old = self.primitive_number(value, node)?;
        let old = self.update_temp(old, &mut stmts, node);
        let new = Expr::Bin {
            op: if node.operator() == SyntaxKind::PlusPlusToken {
                "+"
            } else {
                "-"
            }
            .into(),
            left: Box::new(old.clone()),
            right: Box::new(Expr::NumLit {
                value: 1.0,
                spelling: None,
                r#type: Type::F64,
                loc: loc.clone(),
            }),
            r#type: Type::F64,
            loc: loc.clone(),
        };
        let new = self.update_temp(new, &mut stmts, node);
        let stored = self.coerce(new.clone(), Type::Dyn, node)?;
        stmts.push(self.checked_dynamic_property_set(node, obj, key, stored)?);
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(if node.kind() == SyntaxKind::PostfixUnaryExpression {
                old
            } else {
                new
            }),
            r#type: Type::F64,
            loc,
        })
    }

    pub(super) fn update_temp(&mut self, init: Expr, stmts: &mut Vec<Stmt>, node: Node) -> Expr {
        let local = Local {
            id: format!("update{}", self.locals.len()),
            name: "update reference value".into(),
            r#type: init.ty(),
            mutable: false,
            boxed: false,
        };
        stmts.push(Stmt::VarDecl {
            local_id: local.id.clone(),
            init,
            loc: self.loc(node),
        });
        let read = Expr::VarRef {
            local_id: local.id.clone(),
            r#type: local.r#type.clone(),
            loc: self.loc(node),
        };
        self.locals.push(local);
        read
    }
}
