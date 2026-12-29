//! Ambient console members keep one stable native sink identity per member.
use super::*;
use source_frontend::prelude::{SymbolId, get_source_file_of_node};

/// A console function read as a value takes any number of values of any type,
/// exactly like a direct call.
pub(super) fn sink_type() -> Type {
    Type::Func {
        rest: true,
        params: vec![Type::Array {
            elem: Box::new(Type::Dyn),
        }],
        ret: Box::new(Type::Void),
    }
}
fn member_name(name: &str) -> Option<&'static str> {
    match name {
        "log" => Some("log"),
        "info" => Some("info"),
        "debug" => Some("debug"),
        "warn" => Some("warn"),
        "error" => Some("error"),
        "dir" => Some("dir"),
        _ => None,
    }
}
fn output_intrinsic(name: &str) -> &'static str {
    if matches!(name, "warn" | "error") {
        "console.error"
    } else {
        "console.log"
    }
}
impl Lowerer<'_> {
    fn standard_declaration(&self, node: Node) -> bool {
        if node.is_nil() {
            return false;
        }
        let file = source_file_info(get_source_file_of_node(node));
        let path = &file.file_name;
        self.console_prelude.as_deref() == Some(path.as_str())
            || matches!(
                crate::project::standard_lib_name(path),
                Some("lib.dom.d.ts" | "lib.webworker.d.ts")
            )
            || (path.contains("/@types/node/")
                && (path.ends_with("/console.d.ts") || path.ends_with("/globals.d.ts")))
            || (path.contains("/bun-types/") && path.ends_with("/globals.d.ts"))
    }

    fn standard_console_symbol(&self, id: u32, global: bool) -> Option<&'static str> {
        if id == 0 {
            return None;
        }
        let symbol = self.checker.sym(SymbolId(id));
        let name = if global {
            (symbol.name.as_ref() == "console").then_some("console")?
        } else {
            member_name(&symbol.name)?
        };
        (!symbol.declarations.is_empty()
            && symbol.declarations.iter().copied().all(|declaration| {
                self.standard_declaration(declaration)
                    && (global || {
                        let owner = declaration.parent();
                        owner.kind() == SyntaxKind::InterfaceDeclaration
                            && owner.name().text() == "Console"
                    })
            }))
        .then_some(name)
    }
    pub(super) fn standard_console_type(&self, id: TypeId) -> bool {
        self.standard_console_symbol(self.checker.ty(id).symbol().0, false)
            .is_some()
    }
    pub(super) fn ambient_console_member(&mut self, node: Node) -> Option<&'static str> {
        if node.kind() != SyntaxKind::PropertyAccessExpression
            || node.expression().kind() != SyntaxKind::Identifier
        {
            return None;
        }
        let receiver = self.symbol(node.expression());
        self.standard_console_symbol(receiver, true)?;
        let member = self.symbol(node.name());
        self.standard_console_symbol(member, false)
    }
    pub(super) fn ignored_console_bind_receiver(&mut self, member: Node, receiver: Node) -> bool {
        if self.ambient_console_member(member).is_none()
            || receiver.kind() != SyntaxKind::Identifier
        {
            return false;
        }
        let symbol = self.symbol(receiver);
        self.standard_console_symbol(symbol, true).is_some()
    }
    pub(super) fn console_value(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let Some(name) = self.ambient_console_member(node) else {
            return Ok(None);
        };
        Ok(Some(self.console_sink_value(name, node)?))
    }
    fn console_sink_value(&mut self, name: &str, node: Node) -> Result<Expr, String> {
        let mut helper = helpers::Helper::new(
            &format!("console_{name}"),
            vec![Type::Array {
                elem: Box::new(Type::Dyn),
            }],
            Type::Void,
            self.loc(node),
        );
        helper.function.rest = true;
        let list = helper.param(0);
        let output = if name == "dir" {
            // A value and its options; the list is this call's own, so an
            // absent one reads an `undefined` appended to it.
            let mut args = Vec::new();
            for (index, name) in ["value index", "options index"].into_iter().enumerate() {
                let missing = self.undefined_value(node)?;
                helper.function.body.push(Stmt::Expression {
                    expr: Expr::ArrayIntrinsic {
                        method: "push".into(),
                        receiver: Box::new(helper.read(&list)),
                        args: vec![missing],
                        r#type: Type::F64,
                        loc: helper.loc(),
                    },
                    loc: helper.loc(),
                });
                let position = helper.local(name, Type::F64, false);
                helper.declare(&position, helper.number(index as f64));
                args.push(helper.get(&list, &position, Type::Dyn));
            }
            Expr::Intrinsic {
                name: "console.dir".into(),
                args,
                r#type: Type::Void,
                loc: helper.loc(),
            }
        } else {
            Expr::Intrinsic {
                name: format!("{}.spread", output_intrinsic(name)),
                args: vec![helper.read(&list)],
                r#type: Type::Void,
                loc: helper.loc(),
            }
        };
        helper.function.body.push(Stmt::Expression {
            expr: output,
            loc: helper.loc(),
        });
        let fn_name = self.install_helper(helper.function);
        self.function_names.insert(
            fn_name.clone(),
            ir::FunctionMetadata {
                name: name.into(),
                length: 0,
                ordinary_prototype: false,
                source: "function () { [native code] }".into(),
            },
        );
        Ok(Expr::Closure {
            fn_name,
            captures: vec![],
            r#type: sink_type(),
            loc: self.loc(node),
        })
    }
    pub(super) fn global_console_value(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let symbol = self.symbol(node);
        if node.kind() != SyntaxKind::Identifier
            || node.text() != "console"
            || self.standard_console_symbol(symbol, true).is_none()
        {
            return Ok(None);
        }
        if self.console_global.is_none() {
            let slot = ir::Global {
                id: "%g.console".into(),
                name: "global console".into(),
                r#type: Type::Dyn,
                mutable: false,
                loc: self.loc(node),
            };
            let mut fields = Vec::new();
            for name in ["log", "info", "debug", "warn", "error", "dir"] {
                let sink = self.console_sink_value(name, node)?;
                fields.push(ir::DynamicField {
                    key: Expr::StrLit {
                        value: name.into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                    value: self.coerce(sink, Type::Dyn, node)?,
                });
            }
            let init = Expr::DynObjLit {
                fields,
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            self.globals.push(slot.clone());
            self.console_global = Some((slot, init));
        }
        let slot = &self.console_global.as_ref().unwrap().0;
        Ok(Some(Expr::VarRef {
            local_id: slot.id.clone(),
            r#type: slot.r#type.clone(),
            loc: self.loc(node),
        }))
    }
    pub(super) fn console_global_prelude(&self) -> Vec<Stmt> {
        self.console_global
            .as_ref()
            .map(|(slot, init)| {
                vec![Stmt::Assign {
                    local_id: slot.id.clone(),
                    initializes_global: true,
                    value: init.clone(),
                    loc: Loc {
                        file: "<builtin>".into(),
                        start: 0,
                        end: 0,
                    },
                }]
            })
            .unwrap_or_default()
    }
    /// Existing projects can supply a narrow ambient console declaration of
    /// their own. Direct primitive calls need its global binding and void
    /// contract, while function values require a recognized standard ABI.
    pub(super) fn declared_console_call_member(&mut self, member: Node) -> Option<&'static str> {
        if member.is_nil()
            || member.kind() != SyntaxKind::PropertyAccessExpression
            || member.expression().kind() != SyntaxKind::Identifier
        {
            return None;
        }
        let name = member_name(member.name().text())?;
        let symbol = self.symbol(member.expression());
        if symbol == 0
            || self.bindings.contains_key(&symbol)
            || self.module_bindings.contains_key(&symbol)
            || self.outer.iter().any(|scope| scope.contains_key(&symbol))
            || self.functions.contains(symbol)
        {
            return None;
        }
        let info = self.checker.sym(SymbolId(symbol));
        if info.name.as_ref() != "console"
            || info.declarations.is_empty()
            || !info.declarations.iter().all(|decl| {
                is_declaration(&source_file_info(get_source_file_of_node(*decl)).file_name)
            })
        {
            return None;
        }
        let ty = self.checker.get_type_at_location(member);
        let signatures = self
            .checker
            .get_signatures_of_type(ty, source_frontend::prelude::SignatureKind::CALL);
        if signatures.is_empty() {
            return None;
        }
        for signature in signatures {
            let result = self.checker.get_return_type_of_signature(signature);
            if !self.checker.ty(result).flags.intersects(TypeFlags::VOID) {
                return None;
            }
        }
        Some(name)
    }

    // A callback can change a captured binding after the checker narrowed
    // it. Console formatting observes the live tag of the stored value.
    fn console_operand(&mut self, node: Node) -> Result<Expr, String> {
        let operand = self.expression(node)?;
        Ok(match operand {
            Expr::DynCheck {
                value,
                r#type:
                    Type::F64 | Type::String | Type::Bool | Type::Bigint | Type::Null | Type::Undefined,
                ..
            } if matches!(value.as_ref(), Expr::VarRef { .. }) => *value,
            value => value,
        })
    }

    pub(super) fn console_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let Some(name) = self
            .ambient_console_member(node.expression())
            .or_else(|| self.declared_console_call_member(node.expression()))
        else {
            return Ok(None);
        };
        if name == "dir" {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if arguments
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
            {
                return Err(self.refuse(node, "console.dir argument spreads are not ported"));
            }
            let mut stmts = Vec::new();
            let mut values = Vec::new();
            for index in 0..arguments.len().max(2) {
                let argument = match arguments.get(index).copied() {
                    Some(argument) => {
                        let value = self.console_operand(argument)?;
                        self.console_value_argument(value, argument)?
                    }
                    None => self.undefined_value(node)?,
                };
                let value = self.construction_local(Type::Dyn, false);
                stmts.push(Stmt::VarDecl {
                    local_id: value.id.clone(),
                    init: argument,
                    loc: self.loc(node),
                });
                if index < 2 {
                    values.push(self.construction_read(&value, node));
                }
            }
            return Ok(Some(Expr::Sequence {
                stmts,
                result: Box::new(Expr::Intrinsic {
                    name: "console.dir".into(),
                    args: values,
                    r#type: Type::Void,
                    loc: self.loc(node),
                }),
                r#type: Type::Void,
                loc: self.loc(node),
            }));
        }
        let source_arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if source_arguments
            .iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            // A rest/spread console call has a runtime-sized argument list.
            let values = self.console_values(node)?;
            return Ok(Some(Expr::Intrinsic {
                name: format!("{}.spread", output_intrinsic(name)),
                args: vec![values],
                r#type: Type::Void,
                loc: self.loc(node),
            }));
        }
        let mut args = Vec::new();
        for arg in source_arguments {
            args.push(self.console_operand(arg)?);
        }
        // The first value can hold placeholders for the ones after it, which
        // then need their JavaScript types.
        let formatted = args.len() > 1
            && match args[0].ty() {
                Type::String => {
                    !matches!(&args[0], Expr::StrLit { value, .. } if !value.contains('%'))
                }
                Type::Dyn => true,
                Type::Union { union_id } => self.unions[union_id].arms.contains(&Type::String),
                _ => false,
            };
        let args = args
            .into_iter()
            .map(|value| {
                if formatted {
                    self.console_value_argument(value, node)
                } else {
                    self.console_argument(value, node)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Expr::Intrinsic {
            name: if formatted {
                format!("{}.format", output_intrinsic(name))
            } else {
                output_intrinsic(name).into()
            },
            args,
            r#type: Type::Void,
            loc: self.loc(node),
        }))
    }

    /// The arguments of a call as one list, in evaluation order.
    pub(super) fn console_values(&mut self, node: Node) -> Result<Expr, String> {
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        let list = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        if arguments
            .iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return self.array_spread_elements(node, arguments, list);
        }
        let mut elems = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = self.console_operand(argument)?;
            elems.push(self.console_value_argument(value, argument)?);
        }
        Ok(Expr::ArrayLit {
            elems,
            r#type: list,
            loc: self.loc(node),
        })
    }

    /// A value the inspector reads. It can call symbol methods of a class that
    /// the program never calls itself.
    fn console_value_argument(&mut self, value: Expr, node: Node) -> Result<Expr, String> {
        let ty = value.ty();
        // The storage of a typed iterator does not tell which collection it
        // came from.
        let source = self.checker.get_type_at_location(node);
        if ty != Type::Dyn
            && self.standard_iterator_type(source)
            && self
                .checker
                .sym(self.checker.ty(source).symbol())
                .name
                .strip_suffix("Iterator")
                .is_some_and(|kind| !kind.is_empty())
        {
            return Err(self.refuse(
                node,
                "inspecting an iterator of a typed collection is not ported",
            ));
        }
        if !matches!(ty, Type::Void | Type::Caught | Type::Dyn)
            && !classes::weak_sets::instance(&ty)
            && self.dynamic_erasure_reason(&ty).is_some()
        {
            return Err(self.refuse(node, "inspecting this console argument is not ported"));
        }
        // Printing a weak collection reads none of its descriptors.
        if classes::weak_sets::instance(&ty) {
            return Ok(Expr::DynFrom {
                value: Box::new(value),
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        self.materialize_erased_symbol_methods(&ty)?;
        self.coerce(value, Type::Dyn, node)
    }

    fn console_argument(&mut self, value: Expr, node: Node) -> Result<Expr, String> {
        let primitive = |ty: &Type| {
            matches!(
                ty,
                Type::F64 | Type::Bigint | Type::String | Type::Bool | Type::Null | Type::Undefined
            )
        };
        // A write from an indexed read can narrow an optional field to a
        // scalar in the checker even if the slot was absent. Inspect the
        // stored union once, before projecting the checker's expected tag.
        if let Expr::UnionNarrow { value: source, .. } = &value
            && matches!(
                source.as_ref(),
                Expr::RecordGet { .. } | Expr::ArrayGet { .. }
            )
            && let Type::Union { union_id } = source.ty()
            && self.unions[union_id].arms.contains(&Type::Undefined)
            && self.unions[union_id].arms.iter().all(primitive)
        {
            let Expr::UnionNarrow { value, .. } = value else {
                unreachable!()
            };
            return self.console_argument(*value, node);
        }
        if matches!(
            value.ty(),
            Type::F64 | Type::String | Type::Bool | Type::Dyn
        ) {
            return Ok(value);
        }
        if value.ty() == Type::Bigint {
            return Ok(self.bigint_operation("bigint.inspect", vec![value], node));
        }
        let (union_id, arms) = match value.ty() {
            Type::Union { union_id } if self.unions[union_id].arms.iter().all(primitive) => {
                (union_id, self.unions[union_id].arms.clone())
            }
            Type::Null | Type::Undefined => {
                let text = if value.ty() == Type::Null {
                    "null"
                } else {
                    "undefined"
                };
                return Ok(Expr::StrLit {
                    value: text.into(),
                    r#type: Type::String,
                    loc: self.loc(node),
                });
            }
            _ => return self.console_value_argument(value, node),
        };
        let mut helper = helpers::Helper::new(
            "console_primitive",
            vec![value.ty()],
            Type::String,
            self.loc(node),
        );
        let parameter = helper.param(0);
        for (tag, arm) in arms.into_iter().enumerate() {
            let read = Expr::UnionNarrow {
                union_id: format!("u{union_id}"),
                tag,
                value: Box::new(helper.read(&parameter)),
                r#type: arm.clone(),
                loc: helper.loc(),
            };
            let formatted = match arm {
                Type::Null | Type::Undefined => Expr::StrLit {
                    value: if arm == Type::Null {
                        "null"
                    } else {
                        "undefined"
                    }
                    .into(),
                    r#type: Type::String,
                    loc: helper.loc(),
                },
                Type::String => read,
                Type::Bigint => self.bigint_operation("bigint.inspect", vec![read], node),
                Type::F64 => {
                    // Console displays -0; String(-0) deliberately does not.
                    let zero = Expr::Bin {
                        op: "===".into(),
                        left: Box::new(read.clone()),
                        right: Box::new(helper.number(0.0)),
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    };
                    let inverse = Expr::Bin {
                        op: "/".into(),
                        left: Box::new(helper.number(1.0)),
                        right: Box::new(read.clone()),
                        r#type: Type::F64,
                        loc: helper.loc(),
                    };
                    let negative = Expr::Bin {
                        op: "<".into(),
                        left: Box::new(inverse),
                        right: Box::new(helper.number(0.0)),
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    };
                    Expr::Ternary {
                        cond: Box::new(Expr::Logical {
                            op: "&&".into(),
                            left: Box::new(zero),
                            right: Box::new(negative),
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        }),
                        then: Box::new(Expr::StrLit {
                            value: "-0".into(),
                            r#type: Type::String,
                            loc: helper.loc(),
                        }),
                        else_: Box::new(Expr::ToString {
                            operand: Box::new(read),
                            r#type: Type::String,
                            loc: helper.loc(),
                        }),
                        r#type: Type::String,
                        loc: helper.loc(),
                    }
                }
                _ => Expr::ToString {
                    operand: Box::new(read),
                    r#type: Type::String,
                    loc: helper.loc(),
                },
            };
            helper.function.body.push(Stmt::If {
                cond: Expr::UnionIsTag {
                    union_id: format!("u{union_id}"),
                    tag,
                    value: Box::new(helper.read(&parameter)),
                    negated: false,
                    r#type: Type::Bool,
                    loc: helper.loc(),
                },
                then: vec![Stmt::Return {
                    value: Some(formatted),
                    loc: helper.loc(),
                }],
                else_: None,
                loc: helper.loc(),
            });
        }
        helper.function.body.push(Stmt::Return {
            value: Some(Expr::StrLit {
                value: String::new(),
                r#type: Type::String,
                loc: helper.loc(),
            }),
            loc: helper.loc(),
        });
        let callee = self.install_helper(helper.function);
        Ok(Expr::Call {
            callee,
            args: vec![value],
            r#type: Type::String,
            loc: self.loc(node),
        })
    }
}
