//! Lexical object bindings retain the owning source and evaluate it once.
use super::*;

pub(super) fn omitted(element: Node) -> bool {
    element.is_nil()
        || element.kind() == SyntaxKind::OmittedExpression
        || (element.kind() == SyntaxKind::BindingElement && element.name().is_nil())
}

pub(super) fn names(name: Node, out: &mut Vec<Node>) {
    if name.is_nil() {
        return;
    }
    if name.kind() == SyntaxKind::Identifier {
        out.push(name);
    } else if matches!(
        name.kind(),
        SyntaxKind::ObjectBindingPattern | SyntaxKind::ArrayBindingPattern
    ) {
        for element in name.elements() {
            if !element.is_nil() && element.kind() == SyntaxKind::BindingElement {
                names(element.name(), out);
            }
        }
    }
}

impl Lowerer<'_> {
    fn namespace_binding_snapshot(
        &mut self,
        pattern: Node,
        source: Node,
        receiver: Expr,
    ) -> Result<Expr, String> {
        let elements = pattern.elements().into_iter().collect::<Vec<_>>();
        if elements
            .iter()
            .any(|element| !element.dot_dot_dot_token().is_nil())
        {
            return Err(self.refuse(
                pattern,
                "module namespace rest bindings require complete export enumeration",
            ));
        }
        let source_type = self.checker.get_type_at_location(source);
        let properties = self.checker.get_properties_of_type(source_type).to_vec();
        let mut fields = Vec::with_capacity(elements.len());
        let mut values = Vec::with_capacity(elements.len());
        for element in elements {
            let export = if element.property_name().is_nil() {
                element.name().text().to_string()
            } else {
                self.data_property_name(element.property_name()).unwrap()
            };
            let Some(mut symbol) = properties
                .iter()
                .copied()
                .find(|symbol| self.checker.sym(*symbol).name.as_ref() == export)
            else {
                return Err(self.refuse(
                    element,
                    &format!("module namespace export {export:?} was not resolved"),
                ));
            };
            if self
                .checker
                .sym(symbol)
                .flags
                .intersects(SymbolFlags::ALIAS)
            {
                symbol = self.checker.get_aliased_symbol(symbol);
            }
            let declaration = self.checker.sym(symbol).value_declaration;
            let class =
                if !declaration.is_nil() && declaration.kind() == SyntaxKind::ClassDeclaration {
                    // Destructured namespace exports can be the first demand
                    // for a native class. Register its declaration identity
                    // before asking for the constructor value; otherwise the
                    // snapshot can read the destination binding while it is
                    // still in its TDZ.
                    if let Some(index) = self.class_symbol(declaration.name()) {
                        Some(self.class_ref(index, declaration.name(), None)?)
                    } else {
                        self.class_value(declaration.name())?
                    }
                } else {
                    None
                };
            let value = if let Some(value) = class {
                value
            } else if let Some(signature) =
                self.request_function(symbol.0, element, functions::UseKind::Value)?
            {
                let ty = Type::Func {
                    rest: signature.rest,
                    params: signature
                        .params
                        .iter()
                        .map(|parameter| parameter.r#type.clone())
                        .collect(),
                    ret: Box::new(signature.return_type.clone()),
                };
                Expr::Closure {
                    fn_name: signature.name,
                    captures: vec![],
                    r#type: ty,
                    loc: self.loc(element),
                }
            } else if !declaration.is_nil() {
                self.expression(declaration.name()).map_err(|error| {
                    format!("{error}; while reading module namespace export {export:?}")
                })?
            } else {
                return Err(self.refuse(
                    element,
                    "module namespace export has no native value declaration",
                ));
            };
            fields.push(ir::Field {
                name: export.clone(),
                r#type: value.ty(),
            });
            values.push(ir::FieldInit {
                name: export,
                value,
                absent: false,
                overflow: false,
            });
        }
        let declared_order = fields.iter().map(|field| field.name.clone()).collect();
        fields.sort_by(|left, right| left.name.cmp(&right.name));
        let shape_id = self.records.len();
        self.records.push(ir::Record {
            id: shape_id,
            fields,
            declared_order,
            tuple: false,
            index_value: None,
        });
        let record = Type::Record { shape_id };
        let mut helper = helpers::Helper::new(
            "namespace_binding_snapshot",
            vec![receiver.ty()],
            record.clone(),
            self.loc(pattern),
        );
        helper.function.body.push(Stmt::Return {
            value: Some(Expr::RecordLit {
                fields: values,
                null_prototype: false,
                r#type: record.clone(),
                loc: self.loc(pattern),
            }),
            loc: self.loc(pattern),
        });
        Ok(Expr::Call {
            callee: self.install_helper(helper.function),
            args: vec![receiver],
            r#type: record,
            loc: self.loc(pattern),
        })
    }

    pub(super) fn validate_object_binding_pattern(
        &self,
        pattern: Node,
        module: bool,
    ) -> Result<(), String> {
        let elements = pattern.elements().into_iter().collect::<Vec<_>>();
        let has_computed = elements.iter().any(|element| {
            !element.property_name().is_nil()
                && element.property_name().kind() == SyntaxKind::ComputedPropertyName
        });
        for (index, element) in elements.iter().enumerate() {
            let rest = !element.dot_dot_dot_token().is_nil();
            let name = element.name();
            let identifier = name.kind() == SyntaxKind::Identifier;
            let nested_object = name.kind() == SyntaxKind::ObjectBindingPattern;
            if (!identifier && !nested_object)
                || (rest
                    && (!identifier
                        || index + 1 != elements.len()
                        || !element.property_name().is_nil()
                        || !element.initializer().is_nil()))
                || (module && !element.initializer().is_nil())
                || (nested_object
                    && !element.initializer().is_nil()
                    && !parameter_abi::is_javascript(*element))
                || (!element.property_name().is_nil()
                    && element.property_name().kind() != SyntaxKind::ComputedPropertyName
                    && self.data_property_name(element.property_name()).is_none())
                || (has_computed && rest && !parameter_abi::is_javascript(*element))
            {
                return Err(self.refuse(
                    *element,
                    "object bindings require named data bindings, supported nested patterns, and a terminal rest",
                ));
            }
            if nested_object {
                self.validate_object_binding_pattern(name, module)?;
            }
        }
        Ok(())
    }

    pub(super) fn object_binding_declaration(
        &mut self,
        declaration: Node,
        mutable: bool,
        module: bool,
    ) -> Result<Vec<Stmt>, String> {
        // Validate the entire pattern before lowering any initializer or binding.
        if declaration.initializer().is_nil()
            || !declaration.type_().is_nil()
            || self
                .validate_object_binding_pattern(declaration.name(), module)
                .is_err()
        {
            return self.destructuring_declaration(
                declaration,
                destructuring::Target::Declare { mutable, module },
            );
        }
        let initializer = declaration.initializer();
        let init = if initializer.kind() == SyntaxKind::ConditionalExpression {
            let inferred = self.ty(initializer)?;
            let elements = declaration
                .name()
                .elements()
                .into_iter()
                .collect::<Vec<_>>();
            let snapshot = self.contains_namespace(&inferred)
                && elements.iter().all(|element| {
                    element.kind() == SyntaxKind::BindingElement
                        && element.name().kind() == SyntaxKind::Identifier
                        && element.dot_dot_dot_token().is_nil()
                });
            if snapshot {
                // A conditional can select either a real module namespace or
                // an ordinary object. Destructuring observes only these named
                // properties, so give both arms one native snapshot layout
                // instead of pretending the object arm has namespace identity.
                let mut fields = elements
                    .iter()
                    .map(|element| {
                        let name = if element.property_name().is_nil() {
                            element.name().text().to_string()
                        } else {
                            self.data_property_name(element.property_name()).unwrap()
                        };
                        let mut ty = self.storage_type(element.name())?;
                        if let Type::Union { union_id } = ty {
                            let arms = &self.unions[union_id].arms;
                            let concrete = arms
                                .iter()
                                .filter(|arm| {
                                    matches!(arm, Type::Array { elem } if **elem != Type::Dyn)
                                })
                                .cloned()
                                .collect::<Vec<_>>();
                            if arms.iter().all(|arm| matches!(arm, Type::Array { .. }))
                                && concrete.len() == 1
                            {
                                // The object alternative commonly contributes
                                // never[]/Array<Dyn> beside a typed namespace
                                // export. Since that branch is an empty literal,
                                // both paths can share the concrete element ABI.
                                ty = concrete[0].clone();
                            }
                        }
                        Ok(ir::Field { name, r#type: ty })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let declared_order = fields.iter().map(|field| field.name.clone()).collect();
                fields.sort_by(|left, right| left.name.cmp(&right.name));
                let shape_id = self.records.len();
                self.records.push(ir::Record {
                    id: shape_id,
                    fields,
                    declared_order,
                    tuple: false,
                    index_value: None,
                });
                self.expected_expression(initializer, Type::Record { shape_id })?
            } else {
                self.expression(initializer)?
            }
        } else {
            self.expression(initializer)?
        };
        // `const { tsImport } = await import('tsx/esm/api')` (raffel) of a target
        // outside the lazy-evaluation subset: the import rejects with JSR1031,
        // so the binding reads from the dynamic value instead of exports.
        let unported_import = {
            let awaited = receivers::reference_node(initializer);
            awaited.kind() == SyntaxKind::AwaitExpression
                && awaited.expression().kind() == SyntaxKind::CallExpression
                && awaited.expression().expression().kind() == SyntaxKind::ImportKeyword
                && self
                    .unported_lazy_imports
                    .contains(&declarations::Key::of(awaited.expression()))
        };
        let init = if unported_import {
            self.expected_expression(initializer, Type::Dyn)?
        } else if self.namespace_capsule(&init.ty()) {
            self.namespace_binding_snapshot(declaration.name(), initializer, init)?
        } else {
            init
        };
        self.object_binding_value(declaration.name(), init, mutable, module, declaration)
    }

    pub(super) fn object_binding_value(
        &mut self,
        pattern: Node,
        init: Expr,
        mutable: bool,
        module: bool,
        owner: Node,
    ) -> Result<Vec<Stmt>, String> {
        let elements = pattern.elements().into_iter().collect::<Vec<_>>();
        let computed_binding = elements.iter().any(|element| {
            !element.property_name().is_nil()
                && element.property_name().kind() == SyntaxKind::ComputedPropertyName
        });
        let class_binding_receiver = if matches!(init.ty(), Type::Classval { .. })
            && owner.kind() == SyntaxKind::VariableDeclaration
        {
            let receiver = primitives::primitive_source(owner.initializer());
            (receiver.kind() == SyntaxKind::Identifier).then_some(receiver)
        } else {
            None
        };
        if self.is_data_view(&init.ty()) {
            return Err(self.refuse(owner, "DataView object bindings are not ported"));
        }
        let data_record_union = match init.ty() {
            Type::Union { union_id } => self.unions[union_id].arms.iter().all(|arm| {
                let Type::Record { shape_id } = arm else {
                    return false;
                };
                let shape = &self.records[*shape_id];
                !shape.tuple
                    && !self.callables.contains_key(shape_id)
                    && !self.enum_shape(*shape_id)
            }),
            _ => false,
        };
        let shape = if let Type::Record { shape_id } = init.ty() {
            let shape = self.records[shape_id].clone();
            if !computed_binding
                && (shape.tuple
                    || self.callables.contains_key(&shape_id)
                    || self.enum_shape(shape_id))
            {
                return Err(self.refuse(
                    owner,
                    "tuple, callable and enum bindings require their native member contracts",
                ));
            }
            Some(shape)
        } else {
            fn represented_binding_source(ty: &Type, unions: &[ir::Union]) -> bool {
                match ty {
                    Type::Union { union_id } => unions[*union_id]
                        .arms
                        .iter()
                        .all(|arm| represented_binding_source(arm, unions)),
                    Type::Dyn
                    | Type::Caught
                    | Type::F64
                    | Type::Bool
                    | Type::String
                    | Type::Bigint
                    | Type::Symbol
                    | Type::Null
                    | Type::Undefined
                    | Type::Object { .. }
                    | Type::Record { .. }
                    | Type::Array { .. }
                    | Type::Classval { .. }
                    | Type::Bytes { .. }
                    | Type::Map { .. }
                    | Type::Set { .. }
                    | Type::Regex => true,
                    _ => false,
                }
            }
            if !data_record_union && !represented_binding_source(&init.ty(), &self.unions) {
                let receiver = match init.ty() {
                    Type::Union { union_id } => format!(
                        "Union {{ union_id: {union_id}, arms: {:?} }}",
                        self.unions[union_id].arms
                    ),
                    other => format!("{other:?}"),
                };
                return Err(self.refuse(
                    owner,
                    &format!(
                        "object bindings require native data records or represented dynamic/primitive sources; receiver is {receiver}",
                    ),
                ));
            }
            None
        };
        let shape = if computed_binding { None } else { shape };
        // `const { byteLength } = chunk` keeps a typed array's numeric members
        // typed, so arithmetic on the bindings stays numeric.
        let numeric_view = matches!(init.ty(), Type::Bytes { .. })
            && elements.iter().all(|element| {
                let key = if element.property_name().is_nil() {
                    element.name()
                } else {
                    element.property_name()
                };
                element.dot_dot_dot_token().is_nil()
                    && element.initializer().is_nil()
                    && element.name().kind() == SyntaxKind::Identifier
                    && key.kind() == SyntaxKind::Identifier
                    && matches!(key.text(), "length" | "byteLength" | "byteOffset")
            });
        let init = if shape.is_none() && !numeric_view {
            self.coerce(init, Type::Dyn, owner)?
        } else {
            init
        };
        let has_rest = elements
            .iter()
            .any(|element| !element.dot_dot_dot_token().is_nil());
        let source = Local {
            id: format!("binding_source{}", self.locals.len()),
            name: "object binding source".into(),
            r#type: init.ty(),
            mutable: false,
            boxed: false,
        };
        self.locals.push(source.clone());
        let mut body = vec![Stmt::VarDecl {
            local_id: source.id.clone(),
            init,
            loc: self.loc(owner),
        }];
        if shape.is_none() && !numeric_view {
            self.ensure_exception_classes(owner)?;
            // RequireObjectCoercible runs even for {}. Do not enumerate keys
            // or use the object-rest layout fence: primitives are valid here.
            let read = self.construction_read(&source, owner);
            body.push(self.destructurable(read, pattern));
            if has_rest {
                body.push(Stmt::Expression {
                    expr: Expr::LibCall {
                        r#fn: "dyn.objectRestCheck".into(),
                        args: vec![self.construction_read(&source, owner)],
                        r#type: Type::Void,
                        loc: self.loc(owner),
                    },
                    loc: self.loc(owner),
                });
            }
        }
        let mut excluded = Vec::new();
        // Computed keys evaluated before a rest element (`const {
        // [HTTP2_HEADER_STATUS]: statusCode, ...realHeaders } = headers` in
        // undici): the rest copy drops them after its static exclusions.
        let mut computed_excluded = Vec::new();
        for element in elements {
            let name = element.name();
            if !element.dot_dot_dot_token().is_nil() {
                let target = if shape.is_none() {
                    Type::Dyn
                } else {
                    self.storage_type(name)?
                };
                let raw =
                    self.coerce(self.construction_read(&source, element), Type::Dyn, element)?;
                let value = self.object_parameter_rest(element, raw, &excluded, target)?;
                let value = if computed_excluded.is_empty() || value.ty() != Type::Dyn {
                    value
                } else {
                    let rest = self.construction_local(Type::Dyn, false);
                    body.push(Stmt::VarDecl {
                        local_id: rest.id.clone(),
                        init: value,
                        loc: self.loc(element),
                    });
                    for key in &computed_excluded {
                        body.push(Stmt::Expression {
                            expr: Expr::LibCall {
                                r#fn: "dyn.keyDeleteComputed".into(),
                                args: vec![
                                    self.construction_read(&rest, element),
                                    self.construction_read(key, element),
                                    Expr::BoolLit {
                                        value: true,
                                        r#type: Type::Bool,
                                        loc: self.loc(element),
                                    },
                                ],
                                r#type: Type::Bool,
                                loc: self.loc(element),
                            },
                            loc: self.loc(element),
                        });
                    }
                    self.construction_read(&rest, element)
                };
                body.push(self.publish_binding(name, value, mutable, module, element)?);
                continue;
            }
            let computed_key = !element.property_name().is_nil()
                && element.property_name().kind() == SyntaxKind::ComputedPropertyName;
            let key = if computed_key {
                None
            } else if element.property_name().is_nil() {
                Some(name.text().to_string())
            } else {
                Some(self.data_property_name(element.property_name()).unwrap())
            };
            if let Some(key) = &key {
                excluded.push(key.clone());
            }
            let obj = Expr::VarRef {
                local_id: source.id.clone(),
                r#type: source.r#type.clone(),
                loc: self.loc(element),
            };
            // Use the field's owning ABI, never a checker-only projection that
            // could drop undefined or substitute a different callable wrapper.
            let value = if let Some(receiver) = class_binding_receiver
                && let Some(key) = &key
                && let Some(value) = self.class_static_method_named(receiver, key, element)?
            {
                value
            } else if let Some(key) = &key
                && numeric_view
            {
                self.bytes_operation(element, obj, key, vec![], Type::F64)
            } else if let Some(shape) = &shape {
                let key = key.as_ref().unwrap();
                if let Some(field) = shape.fields.iter().find(|field| field.name == *key) {
                    Expr::RecordGet {
                        obj: Box::new(obj),
                        shape_id: format!("r{}", shape.id),
                        field: key.clone(),
                        r#type: field.r#type.clone(),
                        loc: self.loc(element),
                    }
                } else {
                    self.dictionary_get(
                        element,
                        obj,
                        Expr::StrLit {
                            value: key.clone(),
                            r#type: Type::String,
                            loc: self.loc(element),
                        },
                    )?
                }
            } else {
                let key = if computed_key && has_rest {
                    let key =
                        self.dynamic_read_key_expression(element.property_name().expression())?;
                    let key = self.coerce(key, Type::Dyn, element)?;
                    let local = self.construction_local(Type::Dyn, false);
                    body.push(Stmt::VarDecl {
                        local_id: local.id.clone(),
                        init: key,
                        loc: self.loc(element),
                    });
                    let read = self.construction_read(&local, element);
                    computed_excluded.push(local);
                    read
                } else if computed_key {
                    self.dynamic_read_key_expression(element.property_name().expression())?
                } else {
                    Expr::StrLit {
                        value: key.unwrap(),
                        r#type: Type::String,
                        loc: self.loc(element),
                    }
                };
                self.dynamic_get(element, obj, key)
            };
            if name.kind() == SyntaxKind::ObjectBindingPattern {
                let value = if element.initializer().is_nil() {
                    value
                } else {
                    // Capture the property read once, including any getter. Only an
                    // undefined result evaluates the default, before nested reads.
                    let raw = self.coerce(value, Type::Dyn, element)?;
                    let read = self.update_temp(raw, &mut body, element);
                    let default = self.expected_expression(element.initializer(), Type::Dyn)?;
                    Expr::Ternary {
                        cond: Box::new(Expr::DynTest {
                            value: Box::new(read.clone()),
                            test: "undefined".into(),
                            negated: false,
                            r#type: Type::Bool,
                            loc: self.loc(element),
                        }),
                        then: Box::new(default),
                        else_: Box::new(read),
                        r#type: Type::Dyn,
                        loc: self.loc(element),
                    }
                };
                body.extend(self.object_binding_value(name, value, mutable, module, element)?);
            } else if element.initializer().is_nil() {
                body.push(self.publish_binding(name, value, mutable, module, element)?);
            } else {
                body.extend(self.bind_default_element(element, value, mutable)?);
            }
        }
        Ok(body)
    }

    pub(super) fn bind_default_element(
        &mut self,
        element: Node,
        value: Expr,
        mutable: bool,
    ) -> Result<Vec<Stmt>, String> {
        let name = element.name();
        // Snapshot the property or iterator slot exactly once. The shared parameter path
        // performs JavaScript's lazy, undefined-only default and exposes prior
        // bindings to the initializer without exposing later bindings.
        let formal = Param {
            local_id: format!("v{}", self.locals.len()),
            name: name.text().into(),
            r#type: value.ty(),
        };
        let mut body = vec![Stmt::VarDecl {
            local_id: formal.local_id.clone(),
            init: value,
            loc: self.loc(element),
        }];
        let symbol = self.symbol(name);
        let cell = self
            .bindings
            .get(&symbol)
            .filter(|local| {
                local.boxed
                    && local.r#type == Type::Dyn
                    && self.recursive_functions.contains_key(&symbol)
            })
            .cloned();
        body.extend(self.bind_parameter(Some(element), &formal)?);
        if let Some(cell) = cell {
            // The default was evaluated against a temporary incoming slot.
            // Publish its final value in the cell already captured by closures.
            let incoming = self
                .bindings
                .insert(symbol, cell)
                .ok_or_else(|| self.refuse(element, "default binding has no native storage"))?;
            let value = self.construction_read(&incoming, element);
            body.push(self.publish_binding(name, value, mutable, false, element)?);
        } else if !mutable {
            let incoming = self
                .bindings
                .get(&symbol)
                .cloned()
                .ok_or_else(|| self.refuse(element, "default binding has no native storage"))?;
            let binding = Local {
                id: format!("v{}", self.locals.len()),
                name: name.text().into(),
                r#type: incoming.r#type.clone(),
                mutable: false,
                boxed: false,
            };
            body.push(Stmt::VarDecl {
                local_id: binding.id.clone(),
                init: self.construction_read(&incoming, element),
                loc: self.loc(element),
            });
            self.locals.push(binding.clone());
            self.bindings.insert(symbol, binding);
        }
        if formal.r#type == Type::Dyn {
            self.var_types.insert(symbol, Type::Dyn);
            self.var_defined.remove(&symbol);
        }
        Ok(body)
    }

    pub(super) fn publish_binding(
        &mut self,
        name: Node,
        value: Expr,
        mutable: bool,
        module: bool,
        node: Node,
    ) -> Result<Stmt, String> {
        let symbol = self.symbol(name);
        let value = if self.reassigned.opened.contains(&name.parent()) {
            self.coerce(value, Type::Dyn, node)?
        } else {
            value
        };
        if name.parent().kind() == SyntaxKind::BindingElement {
            let mut root = name.parent();
            while matches!(
                root.kind(),
                SyntaxKind::BindingElement
                    | SyntaxKind::ObjectBindingPattern
                    | SyntaxKind::ArrayBindingPattern
            ) {
                root = root.parent();
            }
            if root.kind() == SyntaxKind::VariableDeclaration
                && root.name().kind() == SyntaxKind::ObjectBindingPattern
                && root.parent().kind() == SyntaxKind::VariableDeclarationList
                && !root
                    .parent()
                    .flags()
                    .intersects(NodeFlags::LET | NodeFlags::CONST)
                && parameter_abi::is_javascript(root)
            {
                let local = self.binding(name)?;
                let value = self.coerce(value, local.r#type, node)?;
                self.var_assignment_fact(symbol, &value);
                return Ok(Stmt::Assign {
                    local_id: local.id,
                    initializes_global: false,
                    value,
                    loc: self.loc(node),
                });
            }
        }
        if let Some(storage) = self.recursive_functions.get(&symbol).cloned()
            && let Some(local) = self.bindings.get(&symbol).cloned()
            && local.r#type == Type::Dyn
            && local.boxed
        {
            let value = self.coerce(value, storage, node)?;
            let value = self.coerce(value, Type::Dyn, node)?;
            if !mutable && let Some(binding) = self.bindings.get_mut(&symbol) {
                binding.mutable = false;
            }
            return Ok(Stmt::Assign {
                local_id: local.id,
                value: Expr::LibCall {
                    r#fn: "lexical.initialize".into(),
                    args: vec![value],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                },
                initializes_global: false,
                loc: self.loc(node),
            });
        }
        if module {
            let local = self.module_binding(name, value.ty(), mutable);
            // Inventory runs before lowering and can retain the checker's
            // structural view even when an assertion/satisfies wrapper lowers
            // the owning literal through Dyn. Publish a checked live view over
            // that same object rather than rejecting the module cell.
            let value = if local.r#type == value.ty() {
                value
            } else {
                self.coerce(value, local.r#type.clone(), node)?
            };
            if local.r#type == Type::Dyn {
                self.var_types.insert(symbol, Type::Dyn);
                self.var_defined.remove(&symbol);
            } else if self.presence_storage(&local.r#type) {
                self.var_types.insert(symbol, local.r#type.clone());
                self.var_assignment_fact(symbol, &value);
            }
            // `const { CIPHER_INFO } = require('./crypto.js')` in several
            // CommonJS modules resolves every name to the one exported
            // binding: the first module initializes its cell and later ones
            // re-assign the same export value.
            let initializes = self.published_module_globals.insert(local.id.clone());
            if !initializes && local.r#type == Type::Dyn {
                self.shared_module_globals.insert(local.id.clone());
            }
            if !initializes {
                if let Some(global) = self.globals.iter_mut().find(|global| global.id == local.id) {
                    global.mutable = true;
                }
                if let Some(binding) = std::sync::Arc::make_mut(&mut self.module_bindings)
                    .values_mut()
                    .find(|binding| binding.id == local.id)
                {
                    binding.mutable = true;
                }
            }
            Ok(Stmt::Assign {
                local_id: local.id,
                initializes_global: initializes,
                value,
                loc: self.loc(node),
            })
        } else {
            let ty = value.ty();
            if ty == Type::Dyn {
                self.var_types.insert(symbol, Type::Dyn);
                self.var_defined.remove(&symbol);
            } else if self.presence_storage(&ty) {
                self.var_types.insert(symbol, ty.clone());
                self.var_assignment_fact(symbol, &value);
            }
            let local = Local {
                id: format!("v{}", self.locals.len()),
                name: name.text().into(),
                r#type: ty,
                mutable,
                boxed: false,
            };
            self.locals.push(local.clone());
            self.bindings.insert(symbol, local.clone());
            Ok(Stmt::VarDecl {
                local_id: local.id,
                init: value,
                loc: self.loc(node),
            })
        }
    }
}
