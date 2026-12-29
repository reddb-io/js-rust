//! Fixed required tuples reuse the IR's positional record layout.
use super::*;
use helpers::Helper;
use source_frontend::flags::ElementFlags;
use source_frontend::prelude::SignatureKind;

impl Lowerer<'_> {
    pub(super) fn variable_tuple_slot(&mut self, node: Node) -> bool {
        if node.is_nil()
            || node.kind() != SyntaxKind::ElementAccessExpression
            || self
                .literal_property_key(node.argument_expression())
                .is_some()
        {
            return false;
        }
        let receiver = self.checker.get_type_at_location(node.expression());
        self.checker.is_tuple_type(receiver)
    }

    pub(super) fn returns_variable_tuple_slot(&mut self, node: Node) -> bool {
        if node.body().is_nil() || parameter_abi::is_javascript(node) {
            return false;
        }
        let mut returns = Vec::new();
        parameter_abi::collect_returns(node.body(), &mut returns);
        returns
            .into_iter()
            .any(|value| self.variable_tuple_slot(value))
    }

    pub(super) fn array_to_tuple_projection(
        &mut self,
        value: Expr,
        target: &Type,
        site: Node,
    ) -> Result<Option<Expr>, String> {
        let Type::Array { elem } = value.ty() else {
            return Ok(None);
        };
        let Type::Record { shape_id } = target else {
            return Ok(None);
        };
        let record = self.records[*shape_id].clone();
        if !record.tuple {
            return Ok(None);
        }
        let mut helper = Helper::new(
            "array_to_tuple",
            vec![Type::Array { elem: elem.clone() }],
            target.clone(),
            self.loc(site),
        );
        let array = helper.param(0);
        let mut fields = Vec::with_capacity(record.declared_order.len());
        for name in &record.declared_order {
            let field = record
                .fields
                .iter()
                .find(|field| &field.name == name)
                .expect("tuple declaration order");
            let index = name.parse::<usize>().expect("numeric tuple position");
            let item = Expr::ArrayGet {
                arr: Box::new(helper.read(&array)),
                index: Box::new(Expr::NumLit {
                    value: index as f64,
                    spelling: None,
                    r#type: Type::F64,
                    loc: helper.loc(),
                }),
                r#type: (*elem).clone(),
                loc: helper.loc(),
            };
            fields.push(ir::FieldInit {
                name: name.clone(),
                value: self.coerce(item, field.r#type.clone(), site)?,
                absent: false,
                overflow: false,
            });
        }
        helper.function.body.push(Stmt::Return {
            value: Some(Expr::RecordLit {
                fields,
                null_prototype: false,
                r#type: target.clone(),
                loc: helper.loc(),
            }),
            loc: helper.loc(),
        });
        Ok(Some(Expr::Call {
            callee: self.install_helper(helper.function),
            args: vec![value],
            r#type: target.clone(),
            loc: self.loc(site),
        }))
    }

    /// A method declaration can widen a builtin's input contract without adding
    /// an own property. Keep the tuple's existing positional storage and aliases.
    /// Data properties, optional methods and other intersections need a separate
    /// runtime representation; they must not disappear into this static view.
    pub(super) fn tuple_intersection_type(&mut self, id: TypeId) -> Option<Type> {
        let parts = self.checker.ty(id).types().to_vec();
        let mut tuple = None;
        for part in parts {
            if self.checker.is_tuple_type(part) {
                if tuple.is_some()
                    || !self
                        .checker
                        .ty(self.checker.ty(part).target())
                        .as_tuple_type()
                        .readonly
                {
                    return None;
                }
                tuple = Some(part);
                continue;
            }
            if !self.checker.get_index_infos_of_type(part).is_empty()
                || !self
                    .checker
                    .get_signatures_of_type(part, SignatureKind::CALL)
                    .is_empty()
                || !self
                    .checker
                    .get_signatures_of_type(part, SignatureKind::CONSTRUCT)
                    .is_empty()
            {
                return None;
            }
            let properties = self.checker.get_properties_of_type(part).to_vec();
            if properties.len() != 1 {
                return None;
            }
            let property = self.checker.sym(properties[0]);
            if property.name.as_ref() != "includes"
                || property
                    .flags
                    .intersects(SymbolFlags::OPTIONAL | SymbolFlags::ACCESSOR)
                || property.declarations.is_empty()
                || !property
                    .declarations
                    .iter()
                    .all(|decl| decl.kind() == SyntaxKind::MethodSignature)
            {
                return None;
            }
            let method = self.checker.get_type_of_symbol(properties[0]);
            for signature in self
                .checker
                .get_signatures_of_type(method, SignatureKind::CALL)
            {
                if !self.checker.sig(signature).type_parameters.is_empty() {
                    return None;
                }
                let result = self.checker.get_return_type_of_signature(signature);
                if !self.checker.ty(result).flags.intersects(TypeFlags::BOOLEAN) {
                    return None;
                }
            }
        }
        self.tuple_type(tuple?)
    }

    pub(super) fn tuple_type(&mut self, id: TypeId) -> Option<Type> {
        let target = self.checker.ty(id).target();
        let source = self.generic_arguments(id);
        let elements = source
            .into_iter()
            .map(|element| self.type_id(element))
            .collect::<Option<Vec<_>>>()?;
        // JavaScript tuples are arrays at runtime. A fixed tuple whose slots
        // all have one native ABI needs no positional record representation;
        // keeping it as an Array preserves identity when it is widened to a
        // readonly T[] field (the common `as const satisfies` pattern).
        if let Some(first) = elements.first()
            && elements.iter().all(|element| element == first)
            && !matches!(
                first,
                Type::Void | Type::Null | Type::Undefined | Type::Stats | Type::Set { .. }
            )
        {
            return Some(Type::Array {
                elem: Box::new(first.clone()),
            });
        }
        if self
            .checker
            .ty(target)
            .as_tuple_type()
            .combined_flags
            .intersects(ElementFlags::NON_REQUIRED)
        {
            return None;
        }
        // An empty tuple has no slot to lay out. Overloads such as
        // `Promise.all<T extends unknown[] | []>` infer it for a `[]` that the
        // program goes on to fill.
        if elements.is_empty() {
            return Some(Type::Array {
                elem: Box::new(Type::Dyn),
            });
        }
        self.intern_tuple(elements)
    }

    pub(super) fn intern_tuple(&mut self, elements: Vec<Type>) -> Option<Type> {
        if elements
            .iter()
            .any(|ty| matches!(ty, Type::Void | Type::Null | Type::Undefined))
        {
            return None;
        }
        let order = (0..elements.len())
            .map(|i| i.to_string())
            .collect::<Vec<_>>();
        let mut fields = order
            .iter()
            .cloned()
            .zip(elements)
            .map(|(name, r#type)| ir::Field { name, r#type })
            .collect::<Vec<_>>();
        fields.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some(record) = self.records.iter().find(|r| r.tuple && r.fields == fields) {
            return Some(Type::Record {
                shape_id: record.id,
            });
        }
        let shape_id = self.records.len();
        self.records.push(ir::Record {
            id: shape_id,
            fields,
            declared_order: order,
            tuple: true,
            index_value: None,
        });
        Some(Type::Record { shape_id })
    }

    pub(super) fn tuple_literal(&mut self, node: Node, target: Type) -> Result<Expr, String> {
        let Type::Record { shape_id } = target else {
            unreachable!()
        };
        let record = self.records[shape_id].clone();
        let nodes = node.elements().into_iter().collect::<Vec<_>>();
        if !record.tuple || nodes.len() != record.fields.len() {
            return Err(self.refuse(node, "tuple literal arity differs from its layout"));
        }
        let fields = nodes
            .into_iter()
            .enumerate()
            .map(|(index, node)| {
                let name = index.to_string();
                let field = record.fields.iter().find(|f| f.name == name).unwrap();
                Ok(ir::FieldInit {
                    name,
                    value: self.expected_expression(node, field.r#type.clone())?,
                    absent: false,
                    overflow: false,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Expr::RecordLit {
            fields,
            null_prototype: false,
            r#type: target,
            loc: self.loc(node),
        })
    }

    pub(super) fn tuple_get(&mut self, node: Node, object: Expr) -> Result<Expr, String> {
        let Type::Record { shape_id } = object.ty() else {
            unreachable!()
        };
        let index = node.argument_expression();
        // Other key expressions may evaluate user code. Never erase them.
        if !matches!(
            index.kind(),
            SyntaxKind::NumericLiteral | SyntaxKind::StringLiteral
        ) {
            return self.numeric_tuple_get(node, object);
        }
        let field = self.records[shape_id]
            .fields
            .iter()
            .find(|f| f.name == index.text())
            .ok_or_else(|| self.refuse(index, "tuple position is outside its layout"))?;
        Ok(Expr::RecordGet {
            obj: Box::new(object),
            shape_id: format!("r{shape_id}"),
            field: field.name.clone(),
            r#type: field.r#type.clone(),
            loc: self.loc(node),
        })
    }

    pub(super) fn numeric_tuple_result(&mut self, shape_id: usize) -> Option<Type> {
        let fields = &self.records[shape_id].fields;
        if fields.is_empty() {
            return Some(Type::Dyn);
        }
        // Keep concrete field slots as exact union arms. Widening an existing
        // tagged slot needs its own tag mapping, rather than a guessed payload.
        if fields
            .iter()
            .any(|field| matches!(field.r#type, Type::Union { .. }))
        {
            return None;
        }
        let mut arms = fields
            .iter()
            .map(|field| field.r#type.clone())
            .collect::<Vec<_>>();
        arms.push(Type::Undefined);
        self.intern_union(arms)
    }

    fn numeric_tuple_get(&mut self, node: Node, object: Expr) -> Result<Expr, String> {
        let Type::Record { shape_id } = object.ty() else {
            unreachable!()
        };
        let index = self.primitive_operand(node.argument_expression())?;
        if index.ty() != Type::F64 {
            return Err(self.refuse(
                node.argument_expression(),
                "variable tuple reads require a represented numeric key",
            ));
        }
        let result = self.numeric_tuple_result(shape_id).ok_or_else(|| self.refuse(node, "tuple numeric lookup requires concrete field slots with a native undefined-capable result"))?;
        let mut helper = Helper::new(
            "tuple_numeric_get",
            vec![object.ty(), Type::F64],
            result.clone(),
            self.loc(node),
        );
        // Capture the owning receiver before evaluating the key. Only the
        // selected field is read, after both source expressions have completed.
        for field in self.records[shape_id].fields.clone() {
            let value = Expr::RecordGet {
                obj: Box::new(helper.read(&helper.param(0))),
                shape_id: format!("r{shape_id}"),
                field: field.name.clone(),
                r#type: field.r#type,
                loc: helper.loc(),
            };
            helper.function.body.push(Stmt::If {
                cond: Expr::Bin {
                    op: "===".into(),
                    left: Box::new(helper.read(&helper.param(1))),
                    right: Box::new(helper.number(field.name.parse::<usize>().unwrap() as f64)),
                    r#type: Type::Bool,
                    loc: helper.loc(),
                },
                then: vec![Stmt::Return {
                    value: Some(self.coerce(value, result.clone(), node)?),
                    loc: helper.loc(),
                }],
                else_: None,
                loc: helper.loc(),
            });
        }
        helper.function.body.push(Stmt::Return {
            value: Some(self.coerce(
                Expr::UnitLit {
                    unit: "undefined",
                    r#type: Type::Undefined,
                    loc: helper.loc(),
                },
                result.clone(),
                node,
            )?),
            loc: helper.loc(),
        });
        Ok(Expr::Call {
            callee: self.install_helper(helper.function),
            args: vec![object, index],
            r#type: result,
            loc: self.loc(node),
        })
    }

    pub(super) fn tuple_includes(&mut self, node: Node) -> Result<Expr, String> {
        let receiver = self.expression(node.expression().expression())?;
        self.tuple_includes_value(node, receiver)
    }

    pub(super) fn tuple_includes_value(
        &mut self,
        node: Node,
        receiver: Expr,
    ) -> Result<Expr, String> {
        let Type::Record { shape_id } = receiver.ty() else {
            unreachable!()
        };
        let mut values = vec![receiver];
        for argument in node.arguments() {
            if argument.kind() == SyntaxKind::SpreadElement {
                return Err(self.refuse(argument, "tuple.includes iterable spreads are not ported"));
            }
            // Type assertions are erased in JavaScript, including assertions on
            // fromIndex. Capture every argument before conversions or searching.
            let value = self.expression(primitives::primitive_source(argument))?;
            values.push(self.primitive_capture(value, argument)?);
        }
        if values.len() == 1 {
            let undefined = Expr::UnitLit {
                unit: "undefined",
                r#type: Type::Undefined,
                loc: self.loc(node),
            };
            values.push(self.primitive_capture(undefined, node)?);
        }
        let fields = self.records[shape_id].fields.clone();
        let mut arms = vec![Type::Undefined, Type::F64];
        for ty in fields
            .iter()
            .map(|f| f.r#type.clone())
            .chain([values[1].ty()])
        {
            let parts = match ty {
                Type::Union { union_id } => self.unions[union_id].arms.clone(),
                ty => vec![ty],
            };
            if parts.iter().any(|ty| {
                !matches!(
                    ty,
                    Type::F64
                        | Type::String
                        | Type::Bool
                        | Type::Symbol
                        | Type::Null
                        | Type::Undefined
                )
            }) {
                return Err(self.refuse(
                    node,
                    "tuple.includes requires represented scalar elements and search values",
                ));
            }
            arms.extend(parts);
        }
        let comparison = self.intern_union(arms).unwrap();
        // Even an empty tuple has a typed comparison domain for helper reuse.
        let Type::Union { union_id } = comparison else {
            return Err(self.refuse(node, "tuple.includes needs a scalar comparison domain"));
        };
        let mut helper = Helper::new(
            "tuple_includes",
            values.iter().map(Expr::ty).collect(),
            Type::Bool,
            self.loc(node),
        );
        let result = |value| Expr::BoolLit {
            value,
            r#type: Type::Bool,
            loc: helper.loc(),
        };
        if fields.is_empty() {
            helper.function.body.push(Stmt::Return {
                value: Some(result(false)),
                loc: helper.loc(),
            });
        } else {
            let offset = helper.local("offset", Type::F64, true);
            let source = if values.len() > 2 {
                self.primitive_number(helper.read(&helper.param(2)), node)?
            } else {
                helper.number(0.0)
            };
            helper.declare(
                &offset,
                Expr::LibCall {
                    r#fn: "math.trunc".into(),
                    args: vec![source],
                    r#type: Type::F64,
                    loc: helper.loc(),
                },
            );
            let loc = helper.loc();
            let binary = |op: &str, left: Expr, right: Expr, ty: Type| {
                if matches!(op, "&&" | "||") {
                    Expr::Logical {
                        op: op.into(),
                        left: Box::new(left),
                        right: Box::new(right),
                        r#type: ty,
                        loc: loc.clone(),
                    }
                } else {
                    Expr::Bin {
                        op: op.into(),
                        left: Box::new(left),
                        right: Box::new(right),
                        r#type: ty,
                        loc: loc.clone(),
                    }
                }
            };
            helper.function.body.push(Stmt::If {
                cond: binary(
                    "!==",
                    helper.read(&offset),
                    helper.read(&offset),
                    Type::Bool,
                ),
                then: vec![Stmt::Assign {
                    local_id: offset.id.clone(),
                    value: helper.number(0.0),
                    initializes_global: false,
                    loc: helper.loc(),
                }],
                else_: None,
                loc: helper.loc(),
            });
            helper.function.body.push(Stmt::If {
                cond: binary("<", helper.read(&offset), helper.number(0.0), Type::Bool),
                then: vec![Stmt::Assign {
                    local_id: offset.id.clone(),
                    value: binary(
                        "+",
                        helper.number(fields.len() as f64),
                        helper.read(&offset),
                        Type::F64,
                    ),
                    initializes_global: false,
                    loc: helper.loc(),
                }],
                else_: None,
                loc: helper.loc(),
            });
            let search = helper.local("search", comparison.clone(), false);
            let scalar_view = |value: Expr| {
                if matches!(value.ty(), Type::Union { .. }) && value.ty() != comparison {
                    let value = self.coerce(value, Type::Dyn, node)?;
                    self.coerce(value, comparison.clone(), node)
                } else {
                    self.coerce(value, comparison.clone(), node)
                }
            };
            helper.declare(&search, scalar_view(helper.read(&helper.param(1)))?);
            let number_tag = self.unions[union_id]
                .arms
                .iter()
                .position(|ty| *ty == Type::F64)
                .unwrap();
            for index in 0..fields.len() {
                let name = index.to_string();
                let field = fields
                    .iter()
                    .find(|field| field.name == name)
                    .expect("required tuple position");
                let item = Expr::RecordGet {
                    obj: Box::new(helper.read(&helper.param(0))),
                    shape_id: format!("r{shape_id}"),
                    field: name,
                    r#type: field.r#type.clone(),
                    loc: helper.loc(),
                };
                let item = scalar_view(item)?;
                let equality = Expr::UnionEq {
                    union_id: format!("u{union_id}"),
                    negated: false,
                    same_value: false,
                    left: Box::new(item.clone()),
                    right: Box::new(helper.read(&search)),
                    r#type: Type::Bool,
                    loc: helper.loc(),
                };
                let is_nan = |value: Expr| {
                    let number = Expr::UnionNarrow {
                        union_id: format!("u{union_id}"),
                        tag: number_tag,
                        value: Box::new(value.clone()),
                        r#type: Type::F64,
                        loc: helper.loc(),
                    };
                    let numeric = Expr::UnionIsTag {
                        union_id: format!("u{union_id}"),
                        tag: number_tag,
                        value: Box::new(value),
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    };
                    binary(
                        "&&",
                        numeric,
                        binary("!==", number.clone(), number, Type::Bool),
                        Type::Bool,
                    )
                };
                // Strict equality covers both signs of zero; add the NaN pair
                // using guarded numeric projections in the existing shared IR.
                let equal = binary(
                    "||",
                    equality,
                    binary("&&", is_nan(item), is_nan(helper.read(&search)), Type::Bool),
                    Type::Bool,
                );
                helper.function.body.push(Stmt::If {
                    cond: binary(
                        "&&",
                        binary(
                            ">=",
                            helper.number(index as f64),
                            helper.read(&offset),
                            Type::Bool,
                        ),
                        equal,
                        Type::Bool,
                    ),
                    then: vec![Stmt::Return {
                        value: Some(Expr::BoolLit {
                            value: true,
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        }),
                        loc: helper.loc(),
                    }],
                    else_: None,
                    loc: helper.loc(),
                });
            }
            helper.function.body.push(Stmt::Return {
                value: Some(Expr::BoolLit {
                    value: false,
                    r#type: Type::Bool,
                    loc: helper.loc(),
                }),
                loc: helper.loc(),
            });
        }
        let callee = self.install_helper(helper.function);
        Ok(Expr::Call {
            callee,
            args: values,
            r#type: Type::Bool,
            loc: self.loc(node),
        })
    }
}
