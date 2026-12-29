//! Class value uses lower to portable typed IR operations.
use super::*;

fn is_class(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
    )
}

impl Lowerer<'_> {
    pub(in crate::frontend) fn error_capture_stack_trace_constructor(
        &mut self,
        node: Node,
    ) -> bool {
        let Some(index) = self.class_symbol(node) else {
            return false;
        };
        self.classes.definitions[index].name == "%Error"
    }

    pub(in crate::frontend) fn lexical_class_index(&self, node: Node) -> Option<usize> {
        if node.kind() != SyntaxKind::Identifier {
            return None;
        }
        let mut ancestor = node.parent();
        while !ancestor.is_nil() && ancestor.kind() != SyntaxKind::SourceFile {
            if matches!(
                ancestor.kind(),
                SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
            ) && !ancestor.name().is_nil()
                && ancestor.name().text() == node.text()
            {
                if let Some(Type::Object { class_name }) = self
                    .instance_this
                    .as_ref()
                    .map(|local| local.r#type.clone())
                    && let Some(index) = self
                        .classes
                        .definitions
                        .iter()
                        .position(|definition| definition.name == class_name)
                    // Only when that receiver's class is this ancestor: a
                    // method of another class can reach this declaration name
                    // (for example a dynamic import of the class).
                    && self.classes.definitions[index].file
                        == source_file_info(get_source_file_of_node(ancestor)).file_name
                {
                    // Method bodies are lowered from checker-owned synthetic
                    // nodes whose class wrapper is not always pointer-equal to
                    // the inventory node. The receiver's nominal layout is the
                    // authoritative lexical owner in an instance body.
                    return Some(index);
                }
                return self.classes.definitions.iter().position(|definition| {
                    definition.node == ancestor
                        || (definition.file == self.file
                            && definition.node.pos() == ancestor.pos()
                            && definition.node.end() == ancestor.end())
                });
            }
            ancestor = ancestor.parent();
        }
        None
    }

    pub(in crate::frontend) fn error_capture_stack_trace_member(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::PropertyAccessExpression
            || node.expression().kind() != SyntaxKind::Identifier
            || node.name().text() != "captureStackTrace"
        {
            return false;
        }
        self.error_capture_stack_trace_constructor(node.expression())
    }

    /// Node exposes `Error.captureStackTrace` as a callable static capability.
    /// Native Error construction already owns the stack state, so invoking the
    /// capability only needs to preserve argument evaluation and return void.
    pub(in crate::frontend) fn error_capture_stack_trace_value(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        if !self.error_capture_stack_trace_member(node) {
            return Ok(None);
        }
        let arguments = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let mut helper = helpers::Helper::new(
            "error_capture_stack_trace",
            vec![arguments.clone()],
            Type::Void,
            self.loc(node),
        );
        helper.function.rest = true;
        let fn_name = self.install_helper(helper.function);
        Ok(Some(Expr::Closure {
            fn_name,
            captures: vec![],
            r#type: Type::Func {
                rest: true,
                params: vec![arguments],
                ret: Box::new(Type::Void),
            },
            loc: self.loc(node),
        }))
    }

    pub(in crate::frontend) fn error_capture_stack_trace_call(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::CallExpression
            || !self.error_capture_stack_trace_member(node.expression())
        {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if arguments.is_empty() || arguments.len() > 2 {
            return Err(self.refuse(
                node,
                "Error.captureStackTrace accepts a target and optional constructor",
            ));
        }
        let args = arguments
            .into_iter()
            .map(|argument| self.expression(argument))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Some(Expr::LibCall {
            r#fn: "error.captureStackTrace".into(),
            args,
            r#type: Type::Void,
            loc: self.loc(node),
        }))
    }

    pub(in crate::frontend) fn class_prototype_data_assignment(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let left = node.left();
        if left.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let prototype = primitives::primitive_source(left.expression());
        if prototype.kind() != SyntaxKind::PropertyAccessExpression
            || prototype.name().text() != "prototype"
        {
            return Ok(None);
        }
        let class_node = prototype.expression();
        let lexical = self.lexical_class_index(class_node);
        let Some(index) = lexical.or_else(|| self.class_symbol(class_node)) else {
            return Ok(None);
        };
        let name = left.name().text().to_string();
        if !self
            .classes
            .prototype_fields
            .contains_key(&(index, name.clone()))
        {
            return Ok(None);
        }
        let class = self.expression(class_node)?;
        if prototype_intrinsic_key(&name) && matches!(class.ty(), Type::Classval { .. }) {
            let value = self.expected_expression(node.right(), Type::Dyn)?;
            let mut stmts = Vec::new();
            let result = self.update_temp(value, &mut stmts, node.right());
            stmts.push(Stmt::Expression {
                expr: Expr::LibCall {
                    r#fn: "class.prototypeSet".into(),
                    args: vec![
                        class,
                        Expr::StrLit {
                            value: name,
                            r#type: Type::String,
                            loc: self.loc(left),
                        },
                        result.clone(),
                    ],
                    r#type: Type::Void,
                    loc: self.loc(node),
                },
                loc: self.loc(node),
            });
            return Ok(Some(Expr::Sequence {
                stmts,
                result: Box::new(result),
                r#type: Type::Dyn,
                loc: self.loc(node),
            }));
        }
        let object = self.coerce(class, Type::Dyn, class_node)?;
        let value = self.expected_expression(node.right(), Type::Dyn)?;
        let mut stmts = Vec::new();
        let result = self.update_temp(value, &mut stmts, node.right());
        stmts.push(self.checked_dynamic_property_set(
            node,
            object,
            Expr::StrLit {
                value: name,
                r#type: Type::String,
                loc: self.loc(left),
            },
            result.clone(),
        )?);
        Ok(Some(Expr::Sequence {
            stmts,
            result: Box::new(result),
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    /// The source class behind `X.prototype`. The checker types the read as an
    /// instance, but the value is the prototype object.
    pub(in crate::frontend) fn class_prototype_owner(&mut self, node: Node) -> Option<usize> {
        if node.kind() != SyntaxKind::PropertyAccessExpression
            || node.name().text() != "prototype"
            || !node.question_dot_token().is_nil()
        {
            return None;
        }
        let symbol = self.symbol(node.name());
        if symbol == 0
            || !self
                .checker
                .sym(source_frontend::prelude::SymbolId(symbol))
                .flags
                .intersects(SymbolFlags::PROTOTYPE)
        {
            return None;
        }
        self.class_symbol(node.expression()).filter(|index| {
            let definition = self.classes.definitions[*index].node;
            !definition.is_nil() && !definition.flags().intersects(NodeFlags::AMBIENT)
        })
    }

    /// `X.prototype`, or a variable without a declared type initialized with it.
    pub(in crate::frontend) fn class_prototype_source(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.kind() != SyntaxKind::Identifier {
            return self.class_prototype_owner(node).is_some();
        }
        let symbol = self.symbol(node);
        if symbol == 0 {
            return false;
        }
        let declaration = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .value_declaration;
        if declaration.is_nil()
            || declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.name().kind() != SyntaxKind::Identifier
            || !declaration.type_().is_nil()
            || declaration.initializer().is_nil()
        {
            return false;
        }
        let initializer = primitives::primitive_source(declaration.initializer());
        self.class_prototype_owner(initializer).is_some()
    }

    /// `X.prototype.run()`, or `X.prototype.run.call(receiver)`. The receiver
    /// need not be an instance of X, so a method that returns `this` does not
    /// return the class the checker names.
    pub(in crate::frontend) fn class_prototype_call(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::CallExpression
            || node.expression().kind() != SyntaxKind::PropertyAccessExpression
        {
            return false;
        }
        let callee = node.expression();
        let method = callee.expression();
        self.class_prototype_source(method)
            || (matches!(callee.name().text(), "call" | "apply")
                && matches!(
                    method.kind(),
                    SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
                )
                && self.class_prototype_source(method.expression()))
    }

    pub(in crate::frontend) fn class_prototype_value(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let Some(index) = self.class_prototype_owner(node) else {
            return Ok(None);
        };
        // `X.prototype.run` needs the erased form of that method. Any other
        // use, own-property queries included, can observe every method the
        // class or its parents declare.
        let parent = node.parent();
        let named = (parent.kind() == SyntaxKind::PropertyAccessExpression
            && parent.expression() == node)
            .then(|| parent.name().text().to_string())
            .filter(|name| {
                !matches!(name.as_str(), "hasOwnProperty" | "propertyIsEnumerable")
                    || self.classes.method(index, name).is_some()
            });
        let mut names = Vec::new();
        let mut current = Some(index);
        for _ in 0..=self.classes.definitions.len() {
            let Some(class) = current else { break };
            let definition = self.classes.definitions[class].node;
            if !definition.is_nil() {
                for member in definition.members() {
                    if member.kind() == SyntaxKind::MethodDeclaration
                        && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                        && matches!(
                            member.name().kind(),
                            SyntaxKind::Identifier | SyntaxKind::StringLiteral
                        )
                    {
                        let name = member.name().text().to_string();
                        if named.as_ref().is_none_or(|named| *named == name)
                            && !names.contains(&name)
                        {
                            names.push(name);
                        }
                    }
                }
            }
            current = self.classes.definitions[class].base;
        }
        self.layout_class(index)?;
        for name in names {
            if let Some((owner, method)) = self.classes.method(index, &name) {
                self.request_dynamic_method(owner, &name, method)?;
            }
        }
        let class = self.expression(node.expression())?;
        let class = self.coerce(class, Type::Dyn, node.expression())?;
        Ok(Some(self.dynamic_get(
            node,
            class,
            Expr::StrLit {
                value: "prototype".into(),
                r#type: Type::String,
                loc: self.loc(node),
            },
        )))
    }

    pub(in crate::frontend) fn class_prototype_data_get(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let prototype = node.expression();
        if prototype.kind() != SyntaxKind::PropertyAccessExpression
            || prototype.name().text() != "prototype"
        {
            return Ok(None);
        }
        let class_node = prototype.expression();
        let lexical = self.lexical_class_index(class_node);
        let Some(index) = lexical.or_else(|| self.class_symbol(class_node)) else {
            return Ok(None);
        };
        let field = node.name().text().to_string();
        // Assigned prototype data has its own store. Declared methods and the
        // members every object inherits are read from the prototype object.
        if self.classes.method(index, &field).is_some()
            && self.class_prototype_owner(prototype).is_some()
        {
            return Ok(None);
        }
        if !self
            .classes
            .prototype_fields
            .contains_key(&(index, field.clone()))
            && (lexical.is_none()
                || (self.class_prototype_owner(prototype).is_some()
                    && matches!(
                        field.as_str(),
                        "constructor"
                            | "hasOwnProperty"
                            | "isPrototypeOf"
                            | "propertyIsEnumerable"
                            | "toString"
                            | "toLocaleString"
                            | "valueOf"
                    )))
        {
            return Ok(None);
        }
        let class_name = self.classes.definitions[index].name.clone();
        let rebound_to_outer_this = if lexical.is_some() {
            let mut scope = class_node.parent();
            while !scope.is_nil()
                && !matches!(
                    scope.kind(),
                    SyntaxKind::FunctionExpression | SyntaxKind::ClassDeclaration
                )
            {
                scope = scope.parent();
            }
            if !scope.is_nil() && scope.kind() == SyntaxKind::FunctionExpression {
                let mut value = scope;
                let mut parent = value.parent();
                while parent.kind() == SyntaxKind::ParenthesizedExpression {
                    value = parent;
                    parent = parent.parent();
                }
                parent.kind() == SyntaxKind::PropertyAccessExpression
                    && parent.expression() == value
                    && parent.name().text() == "call"
                    && parent.parent().kind() == SyntaxKind::CallExpression
                    && parent
                        .parent()
                        .arguments()
                        .into_iter()
                        .next()
                        .is_some_and(|receiver| receiver.kind() == SyntaxKind::ThisKeyword)
            } else {
                false
            }
        } else {
            false
        };
        let owner = self.instance_this.as_ref().and_then(|local| {
            (matches!(&local.r#type, Type::Object { class_name: current }
                if lexical.is_some() || self.classes.subclass(current, &class_name))
                || (local.r#type == Type::Dyn && rebound_to_outer_this))
                .then(|| Expr::VarRef {
                    local_id: local.id.clone(),
                    r#type: local.r#type.clone(),
                    loc: self.loc(node),
                })
        });
        if owner.is_none() && prototype_intrinsic_key(&field) {
            let class = self.expression(class_node)?;
            if matches!(class.ty(), Type::Classval { .. }) {
                return Ok(Some(Expr::LibCall {
                    r#fn: "class.prototypeGet".into(),
                    args: vec![
                        class,
                        Expr::StrLit {
                            value: field,
                            r#type: Type::String,
                            loc: self.loc(node),
                        },
                    ],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                }));
            }
        }
        let value = if let Some(instance) = owner {
            self.coerce(instance, Type::Dyn, node)?
        } else {
            let class = self.expression(class_node)?;
            self.coerce(class, Type::Dyn, class_node)?
        };
        Ok(Some(self.dynamic_get(
            node,
            value,
            Expr::StrLit {
                value: field,
                r#type: Type::String,
                loc: self.loc(node),
            },
        )))
    }

    pub(in crate::frontend) fn class_prototype_data_set(
        &mut self,
        node: Node,
    ) -> Result<Option<Stmt>, String> {
        let left = node.left();
        if left.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let prototype = primitives::primitive_source(left.expression());
        if prototype.kind() != SyntaxKind::PropertyAccessExpression
            || prototype.name().text() != "prototype"
        {
            return Ok(None);
        }
        let class_node = prototype.expression();
        let Some(index) = self
            .lexical_class_index(class_node)
            .or_else(|| self.class_symbol(class_node))
        else {
            return Ok(None);
        };
        let name = left.name().text().to_string();
        if !self
            .classes
            .prototype_fields
            .contains_key(&(index, name.clone()))
        {
            return Ok(None);
        }
        let definition = self.classes.definitions[index].node;
        // Built-in classes have no source members to inspect or replace.
        if definition.is_nil() {
            return Err(self.refuse(left, "built-in prototype writes are not ported"));
        }
        if definition.members().into_iter().any(|member| {
            member.modifier_flags().intersects(ModifierFlags::STATIC)
                && !member.name().is_nil()
                && member.name().text() == name
        }) {
            return Err(self.refuse(
                left,
                "prototype data and static data with the same name require separate descriptor storage",
            ));
        }
        // Replacing a declared method changes the object that already holds it.
        if self.classes.method(index, &name).is_some()
            && let Some(object) = self.class_prototype_value(prototype)?
        {
            let value = self.expected_expression(node.right(), Type::Dyn)?;
            return self
                .checked_dynamic_property_set(
                    node,
                    object,
                    Expr::StrLit {
                        value: name,
                        r#type: Type::String,
                        loc: self.loc(left),
                    },
                    value,
                )
                .map(Some);
        }
        let class = self.expression(class_node)?;
        let Type::Classval { .. } = class.ty() else {
            return Err(self.refuse(
                class_node,
                "prototype data requires a native class identity",
            ));
        };
        if prototype_intrinsic_key(&name) {
            // `NodeError.prototype.name = ...`: a function intrinsic on the
            // class object; the prototype keeps its own data slot.
            let value = self.expected_expression(node.right(), Type::Dyn)?;
            return Ok(Some(Stmt::Expression {
                expr: Expr::LibCall {
                    r#fn: "class.prototypeSet".into(),
                    args: vec![
                        class,
                        Expr::StrLit {
                            value: name,
                            r#type: Type::String,
                            loc: self.loc(left),
                        },
                        value,
                    ],
                    r#type: Type::Void,
                    loc: self.loc(node),
                },
                loc: self.loc(node),
            }));
        }
        let object = Expr::DynFrom {
            value: Box::new(class),
            r#type: Type::Dyn,
            loc: self.loc(prototype),
        };
        let value = self.expected_expression(node.right(), Type::Dyn)?;
        self.checked_dynamic_property_set(
            node,
            object,
            Expr::StrLit {
                value: name,
                r#type: Type::String,
                loc: self.loc(left),
            },
            value,
        )
        .map(Some)
    }

    pub(in crate::frontend) fn guarded_class_initializer(&mut self, decl: Node) -> bool {
        if decl.is_nil()
            || decl.kind() != SyntaxKind::VariableDeclaration
            || !parameter_abi::is_javascript(decl)
        {
            return false;
        }
        let init = decl.initializer();
        !init.is_nil()
            && init.kind() == SyntaxKind::ConditionalExpression
            && init.when_true().kind() == SyntaxKind::Identifier
            && init.condition().kind() == SyntaxKind::BinaryExpression
            && init.condition().left().kind() == SyntaxKind::TypeOfExpression
            && self.symbol(init.condition().left().expression()) == self.symbol(init.when_true())
            && self.class_symbol(init.when_true()).is_some()
    }

    /// `new value(...list)` for a constructor value: the argument count is
    /// known only at run time.
    fn spread_constructor_call(
        &mut self,
        node: Node,
        callee: Expr,
    ) -> Result<Option<Expr>, String> {
        if !node
            .arguments()
            .into_iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Ok(None);
        }
        self.class_list_constructor(node)?;
        let callee = self.coerce(callee, Type::Dyn, node.expression())?;
        Ok(Some(Expr::LibCall {
            r#fn: "dyn.constructSpread".into(),
            args: vec![
                callee,
                self.erased_arguments(node)?,
                Expr::StrLit {
                    value: destructuring::spelled(node.expression()),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
            ],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    pub(in crate::frontend) fn dynamic_class_new(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        // `new WebAssembly.RuntimeError(...)` with WebAssembly absent from
        // native binaries: reading the root throws the ReferenceError Node
        // would also throw for a missing global, before any construction.
        let mut root = node.expression();
        while root.kind() == SyntaxKind::PropertyAccessExpression {
            root = root.expression();
        }
        // The checker can see a union of incompatible signatures for an
        // ambient constructor and its fallback. Construct the live value.
        let guarded = node.expression().kind() == SyntaxKind::Identifier && {
            let id = self.symbol(node.expression());
            id != 0
                && self.guarded_class_initializer(self.checker.sym(SymbolId(id)).value_declaration)
        };
        if guarded
            || root.kind() == SyntaxKind::Identifier
                && root.text() != "File"
                && (self.unavailable_ambient_typeof(root) || self.webassembly_global(root))
        {
            let callee = self.expression(node.expression())?;
            // Keep the live constructor instead of projecting it into the
            // checker's structural union of callable records.
            let callee = match callee {
                Expr::DynCheck {
                    value,
                    r#type: Type::Union { .. },
                    ..
                } if guarded => *value,
                other => self.coerce(other, Type::Dyn, node.expression())?,
            };
            let arity = node.arguments().len();
            let mut args = vec![callee];
            args.extend(self.method_arguments(node, &vec![Type::Dyn; arity])?);
            return Ok(Some(Expr::LibCall {
                r#fn: "dyn.constructCallable".into(),
                args,
                r#type: Type::Dyn,
                loc: self.loc(node),
            }));
        }
        let result = self.ty(node)?;
        if result != Type::Dyn && !self.live_class_receiver(node.expression()) {
            // `new Ctor(...)` through a constructor-only annotation (`type C =
            // new (...) => Like`) whose value is obtained at runtime: construct
            // dynamically, then check the instance against the declared view.
            if self.ty(node.expression()) != Ok(Type::Dyn)
                || self.class_symbol(node.expression()).is_some()
            {
                return Ok(None);
            }
        }
        let callee = self.expression(node.expression())?;
        let callee = if matches!(callee.ty(), Type::Classval { .. }) {
            self.coerce(callee, Type::Dyn, node.expression())?
        } else {
            callee
        };
        let callable = match callee.ty() {
            Type::Func { .. } => true,
            Type::Record { shape_id } => self.callables.contains_key(&shape_id),
            // A hoisted `var F = function () {...}` read before flow narrowing
            // (inside another function) is `Func | undefined`: construct the
            // live value; an undefined one throws Node's TypeError.
            Type::Union { union_id } => self.unions[union_id]
                .arms
                .iter()
                .any(|arm| matches!(arm, Type::Func { .. })),
            _ => false,
        };
        if (callable || callee.ty() == Type::Dyn)
            && let Some(value) = self.spread_constructor_call(node, callee.clone())?
        {
            return self.coerce(value, result, node).map(Some);
        }
        if callable {
            let callee = self.coerce(callee, Type::Dyn, node.expression())?;
            let arity = node.arguments().len();
            let mut args = vec![callee];
            args.extend(self.method_arguments(node, &vec![Type::Dyn; arity])?);
            let value = Expr::LibCall {
                r#fn: "dyn.constructCallable".into(),
                args,
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            return self.coerce(value, result, node).map(Some);
        }
        if callee.ty() != Type::Dyn {
            return Ok(None);
        }
        let arity = node.arguments().len();
        let arguments = self.method_arguments(node, &vec![Type::Dyn; arity])?;
        self.ensure_exception_classes(node)?;
        let mut types = vec![Type::Dyn, Type::String];
        types.extend(vec![Type::Dyn; arity]);
        let helper = helpers::Helper::new("dynamic_construct", types, Type::Dyn, self.loc(node));
        let name = self.install_helper(helper.function);
        if !self
            .dynamic_constructors
            .iter()
            .any(|(existing, _, _)| *existing == name)
        {
            self.dynamic_constructors
                .push((name.clone(), Some(arity), node));
            // `new (context.WeakMap)()` and `new (context.WeakSet)()` reach
            // the native collections through a value, so their storage
            // layouts must exist.
            self.private_table_constructor(node)?;
            self.weak_set_class(node);
        }
        fn constructor_name(node: Node) -> String {
            match node.kind() {
                SyntaxKind::Identifier => node.text().into(),
                SyntaxKind::PropertyAccessExpression => format!(
                    "{}.{}",
                    constructor_name(node.expression()),
                    node.name().text()
                ),
                _ => "value".into(),
            }
        }
        let mut args = vec![
            callee,
            Expr::StrLit {
                value: format!(
                    "{} is not a constructor",
                    constructor_name(node.expression())
                ),
                r#type: Type::String,
                loc: self.loc(node),
            },
        ];
        args.extend(arguments);
        let value = Expr::Call {
            callee: name,
            args,
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        self.coerce(value, result, node).map(Some)
    }

    /// Classes constructed from an argument list known only at run time, as
    /// `new C(...args)` and `Reflect.construct(C, args)` do through a value.
    pub(in crate::frontend) fn class_list_constructor(&mut self, site: Node) -> Result<(), String> {
        self.ensure_exception_classes(site)?;
        let types = vec![Type::Dyn, Type::String, Type::Dyn];
        let helper = helpers::Helper::new("class_list_construct", types, Type::Dyn, self.loc(site));
        let name = self.install_helper(helper.function);
        if !self
            .dynamic_constructors
            .iter()
            .any(|(existing, _, _)| *existing == name)
        {
            self.dynamic_constructors.push((name, None, site));
        }
        Ok(())
    }

    pub(in crate::frontend) fn populate_dynamic_constructors(&mut self) -> Result<(), String> {
        let candidates = self
            .classes
            .definitions
            .iter()
            .enumerate()
            .filter_map(|(index, class)| {
                // Runtime error constructors take their arguments through
                // the live callable below, which sets message and cause.
                let runtime = self.classes.layouts[index]
                    .as_ref()
                    .is_some_and(|layout| layout.runtime);
                ((!class.node.is_nil() || constructors::takes_options(&class.name)) && !runtime)
                    .then(|| {
                        class
                            .signature
                            .as_ref()
                            .map(|signature| (index, signature.clone()))
                    })
                    .flatten()
            })
            .collect::<Vec<_>>();
        // One test per class in every constructor helper grows with the number
        // of classes times the number of helpers. Larger programs construct
        // every class value through the list form, which has one small function
        // per class and dispatches on the class layout.
        const INLINE_CLASSES: usize = 16;
        let share_classes = candidates.len() > INLINE_CLASSES;
        let fixed = self
            .dynamic_constructors
            .iter()
            .find(|(_, arity, _)| arity.is_some())
            .map(|(_, _, site)| *site);
        if let (true, Some(site)) = (share_classes, fixed) {
            self.class_list_constructor(site)?;
        }
        let requests = self.dynamic_constructors.clone();
        for (name, arity, site) in requests.into_inner() {
            let mut types = vec![Type::Dyn, Type::String];
            types.extend(vec![Type::Dyn; arity.unwrap_or(1)]);
            let mut helper =
                helpers::Helper::new("dynamic_construct", types, Type::Dyn, self.loc(site));
            helper.function.name = name.clone();
            let constructor = helper.param(0);
            // Other built-in constructors take a run-time list directly, so the
            // list form covers classes and the typed Set and Promise storage.
            let argument = |helper: &helpers::Helper, index: usize| match arity {
                Some(_) => helper.read(&helper.param(index + 2)),
                None => Expr::DynKeyGet {
                    value: Box::new(helper.read(&argument_list(helper))),
                    key: Box::new(Expr::StrLit {
                        value: index.to_string(),
                        r#type: Type::String,
                        loc: helper.loc(),
                    }),
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                },
            };
            if let Some(arity) = arity {
                let regex_constructor = Expr::LibCall {
                    r#fn: "regex.constructorValue".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                };
                helper.function.body.push(Stmt::If {
                    cond: Expr::DynScalarEq {
                        left: Box::new(helper.read(&constructor)),
                        right: Box::new(regex_constructor),
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    then: vec![Stmt::Return {
                        value: Some(Expr::LibCall {
                            r#fn: "regex.constructDynamic".into(),
                            args: (0..arity)
                                .map(|i| helper.read(&helper.param(i + 2)))
                                .collect(),
                            r#type: Type::Dyn,
                            loc: helper.loc(),
                        }),
                        loc: helper.loc(),
                    }],
                    else_: None,
                    loc: helper.loc(),
                });
                if (1..=2).contains(&arity) && self.better_sqlite_used {
                    let marker = Expr::LibCall {
                        r#fn: "sqlite.betterConstructorValue".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc: helper.loc(),
                    };
                    let open = Expr::LibCall {
                        r#fn: "sqlite.betterOpen".into(),
                        args: (0..arity)
                            .map(|i| helper.read(&helper.param(i + 2)))
                            .collect(),
                        r#type: Type::Dyn,
                        loc: helper.loc(),
                    };
                    helper.function.body.push(Stmt::If {
                        cond: Expr::DynScalarEq {
                            left: Box::new(helper.read(&constructor)),
                            right: Box::new(marker),
                            negated: false,
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        },
                        then: vec![Stmt::Return {
                            value: Some(open),
                            loc: helper.loc(),
                        }],
                        else_: None,
                        loc: helper.loc(),
                    });
                }
            }
            let marker = Expr::LibCall {
                r#fn: "set.constructorValue".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: helper.loc(),
            };
            let set = Expr::SetNew {
                seed: (arity != Some(0)).then(|| Box::new(argument(&helper, 0))),
                r#type: Type::Set {
                    elem: Box::new(Type::Dyn),
                },
                loc: helper.loc(),
            };
            let set = self.coerce(set, Type::Dyn, site)?;
            helper.function.body.push(Stmt::If {
                cond: Expr::DynScalarEq {
                    left: Box::new(helper.read(&constructor)),
                    right: Box::new(marker),
                    negated: false,
                    r#type: Type::Bool,
                    loc: helper.loc(),
                },
                then: vec![Stmt::Return {
                    value: Some(set),
                    loc: helper.loc(),
                }],
                else_: None,
                loc: helper.loc(),
            });
            if arity == Some(0) {
                let marker = Expr::LibCall {
                    r#fn: "map.constructorValue".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                };
                let map = Expr::MapNew {
                    seed: vec![],
                    r#type: Type::Map {
                        key: Box::new(Type::Dyn),
                        value: Box::new(Type::Dyn),
                    },
                    loc: helper.loc(),
                };
                let map = self.coerce(map, Type::Dyn, site)?;
                helper.function.body.push(Stmt::If {
                    cond: Expr::DynScalarEq {
                        left: Box::new(helper.read(&constructor)),
                        right: Box::new(marker),
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    then: vec![Stmt::Return {
                        value: Some(map),
                        loc: helper.loc(),
                    }],
                    else_: None,
                    loc: helper.loc(),
                });
            }
            if arity == Some(1) {
                // `new (global.FinalizationRegistry || Fake)(cleanup)`
                // (thread-stream) reaches the native weak constructors.
                for (marker_fn, intrinsic) in [
                    ("weakRef.constructorValue", "weakRef.new"),
                    (
                        "finalizationRegistry.constructorValue",
                        "finalizationRegistry.new",
                    ),
                ] {
                    let marker = Expr::LibCall {
                        r#fn: marker_fn.into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc: helper.loc(),
                    };
                    let value = Expr::Intrinsic {
                        name: intrinsic.into(),
                        args: vec![helper.read(&helper.param(2))],
                        r#type: Type::Dyn,
                        loc: helper.loc(),
                    };
                    helper.function.body.push(Stmt::If {
                        cond: Expr::DynScalarEq {
                            left: Box::new(helper.read(&constructor)),
                            right: Box::new(marker),
                            negated: false,
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        },
                        then: vec![Stmt::Return {
                            value: Some(value),
                            loc: helper.loc(),
                        }],
                        else_: None,
                        loc: helper.loc(),
                    });
                }
            }
            if matches!(arity, None | Some(1)) {
                let marker = Expr::LibCall {
                    r#fn: "promise.constructorValue".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                };
                let promise = Expr::LibCall {
                    r#fn: "promise.construct".into(),
                    args: vec![argument(&helper, 0)],
                    r#type: Type::Promise {
                        inner: Box::new(Type::Dyn),
                    },
                    loc: helper.loc(),
                };
                let promise = self.coerce(promise, Type::Dyn, site)?;
                helper.function.body.push(Stmt::If {
                    cond: Expr::DynScalarEq {
                        left: Box::new(helper.read(&constructor)),
                        right: Box::new(marker),
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    then: vec![Stmt::Return {
                        value: Some(promise),
                        loc: helper.loc(),
                    }],
                    else_: None,
                    loc: helper.loc(),
                });
            }
            for (index, params) in &candidates {
                let index = *index;
                if arity.is_some() && share_classes {
                    break;
                }
                let class_name = self.classes.definitions[index].name.clone();
                let class_type = Type::Classval {
                    class_name: class_name.clone(),
                };
                let class = Expr::ClassRef {
                    class_name: class_name.clone(),
                    r#type: class_type.clone(),
                    loc: helper.loc(),
                };
                let Ok(identity) = self.coerce(class, Type::Dyn, site) else {
                    continue;
                };
                let result = if self.class_may_replace_instance(&class_name) {
                    Type::Dyn
                } else {
                    self.classes.object(index)
                };
                if self.dynamic_erasure_reason(&result).is_some() {
                    continue;
                }
                let mut own = arity.is_none().then(|| {
                    helpers::Helper::new(
                        &format!("class_construct_{index}"),
                        vec![class_type.clone(), Type::Dyn],
                        Type::Dyn,
                        helper.loc(),
                    )
                });
                let target = own.as_ref().unwrap_or(&helper);
                let mut arguments = Vec::new();
                let mut compatible = true;
                let rest = self
                    .constructor_takes_rest(index)
                    .then(|| params.len().checked_sub(2))
                    .flatten();
                for (position, param) in params.iter().skip(1).enumerate() {
                    if rest == Some(position) {
                        let Type::Array { elem } = &param.r#type else {
                            compatible = false;
                            break;
                        };
                        let Some(arity) = arity else {
                            let tail = Expr::DynInvoke {
                                recv: Box::new(target.read(&argument_list(target))),
                                callee_name: "arguments".into(),
                                method: "slice".into(),
                                optional: false,
                                args: vec![Expr::DynFrom {
                                    value: Box::new(helper.number(position as f64)),
                                    r#type: Type::Dyn,
                                    loc: helper.loc(),
                                }],
                                r#type: Type::Dyn,
                                loc: helper.loc(),
                            };
                            let Ok(tail) = self.coerce(tail, param.r#type.clone(), site) else {
                                compatible = false;
                                break;
                            };
                            arguments.push(tail);
                            continue;
                        };
                        let elems = (position..arity)
                            .map(|extra| {
                                let value = helper.read(&helper.param(extra + 2));
                                self.coerce(value, (**elem).clone(), site)
                            })
                            .collect::<Result<Vec<_>, _>>();
                        let Ok(elems) = elems else {
                            compatible = false;
                            break;
                        };
                        arguments.push(Expr::ArrayLit {
                            elems,
                            r#type: param.r#type.clone(),
                            loc: helper.loc(),
                        });
                        continue;
                    }
                    let source = if arity.is_none_or(|arity| position < arity) {
                        argument(target, position)
                    } else {
                        Expr::UnitLit {
                            unit: "undefined",
                            r#type: Type::Undefined,
                            loc: helper.loc(),
                        }
                    };
                    match self.coerce(source, param.r#type.clone(), site) {
                        Ok(value) => arguments.push(value),
                        Err(_) => {
                            compatible = false;
                            break;
                        }
                    }
                }
                if !compatible {
                    continue;
                }
                let callee = match arity {
                    None => target.read(&target.param(0)),
                    Some(_) => Expr::DynCheck {
                        value: Box::new(helper.read(&constructor)),
                        r#type: class_type,
                        loc: helper.loc(),
                    },
                };
                let value = Expr::NewValue {
                    callee: Box::new(callee),
                    args: arguments,
                    r#type: result,
                    loc: helper.loc(),
                };
                let value = self.coerce(value, Type::Dyn, site)?;
                if let Some(mut own) = own.take() {
                    own.function.body.push(Stmt::Return {
                        value: Some(value),
                        loc: helper.loc(),
                    });
                    self.install_helper(own.function);
                    continue;
                }
                helper.function.body.push(Stmt::If {
                    // Class expressions evaluated at runtime create distinct
                    // class identities that share the static layout.
                    cond: Expr::LibCall {
                        r#fn: "dyn.classLayoutIs".into(),
                        args: vec![helper.read(&constructor), identity],
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    then: vec![Stmt::Return {
                        value: Some(value),
                        loc: helper.loc(),
                    }],
                    else_: None,
                    loc: helper.loc(),
                });
            }
            let loc = helper.loc();
            let error = |message: Expr| Stmt::Throw {
                value: Expr::LibCall {
                    r#fn: "error.new".into(),
                    args: vec![message],
                    r#type: Type::Object {
                        class_name: "%TypeError".into(),
                    },
                    loc: loc.clone(),
                },
                loc: loc.clone(),
            };
            if arity.is_some() {
                helper.function.body.push(Stmt::If {
                    cond: Expr::DynTest {
                        value: Box::new(helper.read(&constructor)),
                        test: "constructor".into(),
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    // Any other function value (an ordinary JavaScript
                    // constructor function, Buffer's species constructor)
                    // constructs through its live callable: prototype link,
                    // `this` binding and object-result rule.
                    then: vec![Stmt::Return {
                        value: Some(Expr::LibCall {
                            r#fn: "dyn.constructCallable".into(),
                            args: std::iter::once(helper.read(&constructor))
                                .chain(
                                    (2..helper.function.params.len())
                                        .map(|index| helper.read(&helper.param(index))),
                                )
                                .collect(),
                            r#type: Type::Dyn,
                            loc: helper.loc(),
                        }),
                        loc: helper.loc(),
                    }],
                    else_: None,
                    loc: helper.loc(),
                });
            }
            helper
                .function
                .body
                .push(error(helper.read(&helper.param(1))));
            let target = self
                .lifted
                .find_mut(&name)
                .expect("registered dynamic constructor helper");
            *target = helper.function;
        }
        Ok(())
    }

    pub(in crate::frontend) fn class_ref(
        &mut self,
        index: usize,
        site: Node,
        prerequisite: Option<Expr>,
    ) -> Result<Expr, String> {
        let runtime = self.classes.layouts[index]
            .as_ref()
            .is_some_and(|class| class.runtime);
        if !runtime {
            self.request_constructor(index)?;
        }
        let class_name = self.classes.definitions[index].name.clone();
        let ty = Type::Classval {
            class_name: class_name.clone(),
        };
        let value = Expr::ClassRef {
            class_name: class_name.clone(),
            r#type: ty.clone(),
            loc: self.loc(site),
        };
        let Some(prerequisite) = prerequisite else {
            return Ok(value);
        };
        let mut helper = helpers::Helper::new(
            &format!("class_{class_name}"),
            vec![prerequisite.ty()],
            ty.clone(),
            self.loc(site),
        );
        helper.function.body.push(Stmt::Return {
            value: Some(value),
            loc: self.loc(site),
        });
        let callee = self.install_helper(helper.function);
        Ok(Expr::Call {
            callee,
            args: vec![prerequisite],
            r#type: ty,
            loc: self.loc(site),
        })
    }

    /// Functions nested in a class member can name the class without reading
    /// `this`. The identity of a class evaluated more than once is only
    /// reachable from the member's receiver, so keep it in a local that those
    /// functions capture.
    pub(in crate::frontend) fn bind_own_class(
        &mut self,
        member: Node,
        receiver: &Local,
    ) -> Result<Vec<Stmt>, String> {
        let class = if is_class(member) {
            member
        } else {
            member.parent()
        };
        if class.is_nil() || !is_class(class) || class.name().is_nil() {
            return Ok(Vec::new());
        }
        let Some(index) = self.lexical_class_index(class.name()) else {
            return Ok(Vec::new());
        };
        if !self.receiver_names_class(index) {
            return Ok(Vec::new());
        }
        let symbol = self.symbol(class.name());
        if symbol == 0 || self.bindings.contains_key(&symbol) {
            return Ok(Vec::new());
        }
        let named = if member == class {
            let derived = self.classes.definitions[index].base.is_some();
            class.members().into_iter().any(|member| {
                // Before its super call, a constructor has no `this` to name
                // the class through (`super([V4UUID.random()].join(""))`).
                let before_this = derived && member.kind() == SyntaxKind::Constructor;
                let constructs = match member.kind() {
                    SyntaxKind::Constructor => true,
                    SyntaxKind::PropertyDeclaration => {
                        !member.modifier_flags().intersects(ModifierFlags::STATIC)
                    }
                    _ => false,
                };
                constructs && self.nested_function_names(member, symbol, before_this)
            })
        } else {
            self.nested_function_names(member, symbol, false)
        };
        if !named {
            return Ok(Vec::new());
        }
        let class_name = self.classes.definitions[index].name.clone();
        let loc = self.loc(class);
        let value = Expr::VarRef {
            local_id: receiver.id.clone(),
            r#type: receiver.r#type.clone(),
            loc: loc.clone(),
        };
        let init = match &receiver.r#type {
            Type::Classval { class_name: owner } if *owner == class_name => value,
            Type::Object { class_name: owner } if self.classes.subclass(owner, &class_name) => {
                Expr::LibCall {
                    r#fn: "class.lexicalConstructor".into(),
                    args: vec![value],
                    r#type: Type::Classval {
                        class_name: class_name.clone(),
                    },
                    loc: loc.clone(),
                }
            }
            Type::Dyn if !member.modifier_flags().intersects(ModifierFlags::STATIC) => {
                let object = self.coerce(
                    value,
                    Type::Object {
                        class_name: class_name.clone(),
                    },
                    class,
                )?;
                Expr::LibCall {
                    r#fn: "class.lexicalConstructor".into(),
                    args: vec![object],
                    r#type: Type::Classval {
                        class_name: class_name.clone(),
                    },
                    loc: loc.clone(),
                }
            }
            _ => return Ok(Vec::new()),
        };
        let local = self.construction_local(init.ty(), false);
        self.bindings.insert(symbol, local.clone());
        self.classes.own_class_symbol = Some(symbol);
        Ok(vec![Stmt::VarDecl {
            local_id: local.id,
            init,
            loc,
        }])
    }

    /// Whether every evaluation of the class creates a new identity that only
    /// a receiver can name.
    pub(super) fn receiver_names_class(&self, index: usize) -> bool {
        let definition = &self.classes.definitions[index];
        definition.token.is_none() && !definition.node.is_nil()
    }

    /// Whether a function or class nested in `node` names `symbol`.
    pub(super) fn nested_function_names(&mut self, node: Node, symbol: u32, nested: bool) -> bool {
        if node.kind() == SyntaxKind::Identifier {
            return nested && self.symbol(node) == symbol;
        }
        let mut found = false;
        node.for_each_child(&mut |child| {
            let nested = nested
                || is_class(child)
                || matches!(
                    child.kind(),
                    SyntaxKind::ArrowFunction
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::FunctionDeclaration
                        | SyntaxKind::MethodDeclaration
                        | SyntaxKind::GetAccessor
                        | SyntaxKind::SetAccessor
                );
            found = found || self.nested_function_names(child, symbol, nested);
            found
        });
        found
    }

    pub(in crate::frontend) fn class_value(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let symbol = self.symbol(node);
        if symbol != 0 && self.classes.own_class_symbol == Some(symbol) {
            let local = self.resolve_binding(symbol, node)?;
            return Ok(Some(Expr::VarRef {
                local_id: local.id,
                r#type: local.r#type,
                loc: self.loc(node),
            }));
        }
        let known_non_class_local = self
            .bindings
            .get(&symbol)
            .or_else(|| self.module_bindings.get(&symbol))
            .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
            .is_some_and(|local| !matches!(local.r#type, Type::Classval { .. }));
        let Some(index) = self
            .lexical_class_index(node)
            .or_else(|| self.classes.symbols.get(&symbol).copied())
            .or_else(|| {
                if known_non_class_local {
                    return None;
                }
                let index = self.class_symbol(node)?;
                self.classes.layouts[index]
                    .as_ref()
                    .is_some_and(|class| class.runtime && class.js_name == node.text())
                    .then_some(index)
            })
        else {
            return Ok(None);
        };
        // A class declaration's inner name is initialized while its static
        // fields run, even though the surrounding lexical binding is in TDZ.
        let mut ancestor = node.parent();
        while !ancestor.is_nil() && ancestor.kind() != SyntaxKind::SourceFile {
            if ancestor.kind() == SyntaxKind::PropertyDeclaration
                && ancestor.modifier_flags().intersects(ModifierFlags::STATIC)
                && ancestor.parent() == self.classes.definitions[index].node
            {
                return self.class_ref(index, node, None).map(Some);
            }
            ancestor = ancestor.parent();
        }
        let mut ancestor = node.parent();
        while !ancestor.is_nil() && ancestor.kind() != SyntaxKind::SourceFile {
            if (ancestor == self.classes.definitions[index].node
                || (self.classes.definitions[index].file == self.file
                    && ancestor.pos() == self.classes.definitions[index].node.pos()
                    && ancestor.end() == self.classes.definitions[index].node.end()))
                && let Some(local) = self.instance_this.as_ref()
            {
                if let Type::Classval { class_name } = &local.r#type
                    && class_name == &self.classes.definitions[index].name
                {
                    return Ok(Some(Expr::VarRef {
                        local_id: local.id.clone(),
                        r#type: local.r#type.clone(),
                        loc: self.loc(node),
                    }));
                }
                let local = local.clone();
                let class_name = self.classes.definitions[index].name.clone();
                // The receiver only names this class's lexical constructor
                // when the body being lowered belongs to it: a foreign method
                // reaching the declaration (for example through a dynamic
                // import of the class) must use the ordinary class value.
                let own_body = self.classes.definitions[index].file == self.file
                    && match &local.r#type {
                        Type::Object {
                            class_name: receiver,
                        } => self.classes.subclass(receiver, &class_name),
                        Type::Dyn => true,
                        _ => false,
                    };
                if !own_body {
                    ancestor = ancestor.parent();
                    continue;
                }
                let object = match local.r#type {
                    Type::Object { .. } => Expr::VarRef {
                        local_id: local.id.clone(),
                        r#type: local.r#type.clone(),
                        loc: self.loc(node),
                    },
                    // An erased `$dynamic` method body receives its receiver
                    // as NativeValue; check it as this class's instance.
                    Type::Dyn => self.coerce(
                        Expr::VarRef {
                            local_id: local.id.clone(),
                            r#type: Type::Dyn,
                            loc: self.loc(node),
                        },
                        Type::Object {
                            class_name: class_name.clone(),
                        },
                        node,
                    )?,
                    _ => {
                        ancestor = ancestor.parent();
                        continue;
                    }
                };
                return Ok(Some(Expr::LibCall {
                    r#fn: "class.lexicalConstructor".into(),
                    args: vec![object],
                    r#type: Type::Classval { class_name },
                    loc: self.loc(node),
                }));
            }
            ancestor = ancestor.parent();
        }
        let Some(token) = self.classes.definitions[index].token.clone() else {
            // An extracted static method can refer to the inner name of a
            // named class expression. Read its stable outer binding, keeping
            // the original class and captures rather than reallocating it.
            let class = self.classes.definitions[index].node;
            if !class.is_nil()
                && class.kind() == SyntaxKind::ClassExpression
                && self.lexical_class_index(node) == Some(index)
                && class.parent().kind() == SyntaxKind::VariableDeclaration
                && class.parent().name().kind() == SyntaxKind::Identifier
                && regex::never_reassigned(class.parent())
            {
                let local = self.binding(class.parent().name())?;
                let value = Expr::VarRef {
                    local_id: local.id,
                    r#type: local.r#type,
                    loc: self.loc(node),
                };
                let ty = Type::Classval {
                    class_name: self.classes.definitions[index].name.clone(),
                };
                return self.coerce(value, ty, node).map(Some);
            }
            // A class expression's own name has no outer binding. In a static
            // method lowered for a subclass receiver (an inherited static) it
            // still names this class, not the receiver.
            let own_expression_name = !class.is_nil()
                && class.kind() == SyntaxKind::ClassExpression
                && self.lexical_class_index(node) == Some(index);
            if own_expression_name
                || self.classes.layouts[index]
                    .as_ref()
                    .is_some_and(|class| class.runtime)
            {
                return self.class_ref(index, node, None).map(Some);
            }
            return Ok(None);
        };
        self.class_ref(index, node, Some(self.read_class_token(&token, node)))
            .map(Some)
    }

    pub(in crate::frontend) fn class_expression(&mut self, node: Node) -> Result<Expr, String> {
        // A factory without a single known layout may still be defined.
        // Refuse only when it evaluates the unsupported class expression.
        if node.kind() == SyntaxKind::ClassExpression
            && let Some(heritage) = self.parameter_heritage(node)
            && self.mixin_base(heritage).is_none()
        {
            let loc = self.loc(node);
            let heritage_value = self.expression(heritage)?;
            return Ok(Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: heritage_value,
                    loc: loc.clone(),
                }],
                result: Box::new(Expr::LibCall {
                    r#fn: "dyn.unportedConstruct".into(),
                    args: vec![Expr::DynFrom {
                        value: Box::new(Expr::StrLit {
                            value: "a class extending a parameter value (class mixin)".into(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    }],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }),
                r#type: Type::Dyn,
                loc,
            });
        }
        let index = self
            .classes
            .definitions
            .iter()
            .position(|d| d.node == node)
            .ok_or_else(|| {
                self.refuse(
                    node,
                    "class expressions require a direct module initializer",
                )
            })?;
        self.resolve_class(index)?;
        self.request_constructor(index)?;
        let host_base = if self.classes.definitions[index].base.is_none() {
            self.host_prototype_base(node)
        } else {
            None
        };
        let function_base = self.function_heritage(index);
        let parent = if host_base.is_none() && function_base.is_none() {
            self.class_heritage_value(node)?.map(Box::new)
        } else {
            None
        };
        let capture_defs = self.classes.definitions[index].captures.clone();
        let captures = capture_defs
            .into_iter()
            .map(|(symbol, capture, ty)| {
                let value = self.expected_expression(capture, ty)?;
                self.box_class_capture(symbol, &value);
                Ok::<_, String>(value)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let class_name = self.classes.definitions[index].name.clone();
        let ty = Type::Classval {
            class_name: class_name.clone(),
        };
        let value = Expr::ClassCreate {
            class_name,
            parent,
            captures,
            r#type: ty.clone(),
            loc: self.loc(node),
        };
        let has_definition_effects = node.members().into_iter().any(|member| {
            let name = member.name();
            member.kind() == SyntaxKind::ClassStaticBlockDeclaration
                || (member.kind() == SyntaxKind::MethodDeclaration
                    && !name.is_nil()
                    && name.kind() == SyntaxKind::ComputedPropertyName)
                || (member.kind() == SyntaxKind::PropertyDeclaration
                    && member.modifier_flags().intersects(ModifierFlags::STATIC)
                    && !member.modifier_flags().intersects(ModifierFlags::AMBIENT))
                || (!name.is_nil() && name.kind() == SyntaxKind::PrivateIdentifier)
        });
        let lazy_statics = self.lazily_assigned_class(node)
            && node.members().into_iter().any(|member| {
                member.kind() == SyntaxKind::MethodDeclaration
                    && member.modifier_flags().intersects(ModifierFlags::STATIC)
            });
        if !has_definition_effects
            && !lazy_statics
            && host_base.is_none()
            && function_base.is_none()
        {
            return Ok(value);
        }
        // Allocate the runtime class identity first. Static field writes must
        // target that exact identity (not the shared layout ClassRef), and the
        // direct sequence keeps enclosing factory captures in scope.
        let class = self.construction_local(ty.clone(), false);
        let mut stmts = vec![Stmt::VarDecl {
            local_id: class.id.clone(),
            init: value,
            loc: self.loc(node),
        }];
        if let Some(base) = host_base {
            let class = self.construction_read(&class, node);
            stmts.push(self.link_host_base(node, base, class)?);
        }
        if let Some(heritage) = function_base {
            let class = self.construction_read(&class, node);
            stmts.push(self.extend_function(node, heritage, class)?);
        }
        stmts.extend(
            self.class_computed_symbol_keys(node, Some(self.construction_read(&class, node)))?,
        );
        stmts.extend(self.initialize_private_storage(index, node)?);
        if lazy_statics {
            let receiver = self.construction_read(&class, node);
            stmts.extend(self.install_static_methods(index, node, None, Some(receiver))?);
        }
        let receiver = self.construction_read(&class, node);
        stmts.extend(self.initialize_static_fields(index, node, Some(receiver))?);
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(self.construction_read(&class, node)),
            r#type: ty,
            loc: self.loc(node),
        })
    }

    fn proven_commonjs_class_heritage(&mut self, expression: Node, class_index: usize) -> bool {
        if self.commonjs_wrapped_default_class(expression) == Some(class_index) {
            return true;
        }
        if expression.kind() != SyntaxKind::Identifier {
            return false;
        }
        let local = self.checker.get_symbol_at_location(expression, false);
        if local.0 == 0 {
            return false;
        }
        let declarations = self.checker.sym(local).declarations.clone();
        if declarations.len() != 1 {
            return false;
        }
        let binding = declarations[0];
        let variable = match binding.kind() {
            SyntaxKind::BindingElement
                if binding.parent().kind() == SyntaxKind::ObjectBindingPattern =>
            {
                binding.parent().parent()
            }
            SyntaxKind::VariableDeclaration
                if binding.name().kind() == SyntaxKind::Identifier
                    && binding.name().text() == expression.text() =>
            {
                binding
            }
            _ => return false,
        };
        if variable.kind() != SyntaxKind::VariableDeclaration
            || !variable.parent().flags().intersects(NodeFlags::CONST)
            || variable.parent().parent().parent().kind() != SyntaxKind::SourceFile
        {
            return false;
        }
        let Some(file) = self.commonjs_require_file(variable.initializer()) else {
            return false;
        };
        let statements = file.statements();
        // A named export can be one of many sequential assignments. Only
        // accept a unique direct write of the exact class declared here.
        // The caller still checks the actual imported value at runtime.
        if binding.kind() == SyntaxKind::BindingElement {
            let wanted = binding.property_name_or_name().text();
            let mut writes = statements.iter().filter_map(|statement| {
                if statement.kind() != SyntaxKind::ExpressionStatement {
                    return None;
                }
                let assignment = statement.expression();
                if assignment.kind() != SyntaxKind::BinaryExpression
                    || assignment.operator_token().kind() != SyntaxKind::EqualsToken
                {
                    return None;
                }
                let member = assignment.left();
                (member.kind() == SyntaxKind::PropertyAccessExpression
                    && member.name().text() == wanted
                    && member.expression().kind() == SyntaxKind::Identifier
                    && member.expression().text() == "exports")
                    .then_some(assignment)
            });
            if let Some(write) = writes.next()
                && writes.next().is_none()
                && commonjs::ambient(self.checker, write.left().expression())
                && write.right().kind() == SyntaxKind::Identifier
                && self.class_symbol(write.right()) == Some(class_index)
                && let source = self.classes.definitions[class_index].node
                && !source.is_nil()
                && source.parent() == file
                && source.end() <= write.pos()
            {
                return true;
            }
        }
        let Some(last) = statements.last() else {
            return false;
        };
        if last.kind() != SyntaxKind::ExpressionStatement {
            return false;
        }
        let export = last.expression();
        if export.kind() != SyntaxKind::BinaryExpression
            || export.operator_token().kind() != SyntaxKind::EqualsToken
            || export.left().kind() != SyntaxKind::PropertyAccessExpression
            || export.left().name().text() != "exports"
            || export.left().expression().kind() != SyntaxKind::Identifier
            || export.left().expression().text() != "module"
        {
            return false;
        }
        if export.right().kind() == SyntaxKind::Identifier {
            let exported = export.right();
            return statements.iter().any(|statement| {
                statement.kind() == SyntaxKind::ClassDeclaration
                    && statement.name().text() == exported.text()
                    && statement == self.classes.definitions[class_index].node
                    && self.checker.get_symbol_at_location(statement.name(), false)
                        == self.checker.get_symbol_at_location(exported, false)
                    && statement.end() <= last.pos()
            });
        }
        if export.right().kind() == SyntaxKind::ClassExpression {
            // `module.exports = class Name {}` publishes the class only after
            // its definition has completed. A top-level const require of that
            // module therefore cannot observe the checker-only undefined arm.
            return export.right() == self.classes.definitions[class_index].node;
        }
        if export.right().kind() != SyntaxKind::ObjectLiteralExpression
            || binding.kind() != SyntaxKind::BindingElement
        {
            return false;
        }
        let wanted = binding.property_name_or_name().text();
        let exported = export
            .right()
            .properties()
            .into_iter()
            .filter(|property| property.name().text() == wanted)
            .collect::<Vec<_>>();
        let [property] = exported.as_slice() else {
            return false;
        };
        if property.kind() != SyntaxKind::ShorthandPropertyAssignment {
            return false;
        }
        statements.iter().any(|statement| {
            statement.kind() == SyntaxKind::ClassDeclaration
                && statement.name().text() == wanted
                && statement == self.classes.definitions[class_index].node
                && statement.end() <= last.pos()
        })
    }

    pub(super) fn class_heritage_value(&mut self, node: Node) -> Result<Option<Expr>, String> {
        for clause in node.heritage_clauses().nodes() {
            if clause.token() != SyntaxKind::ExtendsKeyword {
                continue;
            }
            let expression = clause
                .types()
                .nodes()
                .into_iter()
                .next()
                .unwrap()
                .expression();
            if let Some(ancestor) = self.loop_class_heritage(expression) {
                // The loop variable selects the actual parent per iteration;
                // the layout base is the candidates' common ancestor.
                let value = self.expression(expression)?;
                let value = self.coerce(value, Type::Dyn, expression)?;
                let class_name = self.classes.definitions[ancestor].name.clone();
                return Ok(Some(Expr::LibCall {
                    r#fn: "class.valueOrSubclass".into(),
                    args: vec![
                        value,
                        Expr::StrLit {
                            value: class_name.clone(),
                            r#type: Type::String,
                            loc: self.loc(expression),
                        },
                    ],
                    r#type: Type::Classval { class_name },
                    loc: self.loc(expression),
                }));
            }
            let index = self
                .collection_base_heritage(expression)
                .or_else(|| self.class_symbol(expression))
                .or_else(|| self.native_member_class(expression))
                .or_else(|| self.assigned_class_heritage(expression))
                .or_else(|| self.commonjs_wrapped_default_class(expression))
                .or_else(|| self.effectful_heritage_class(expression))
                .or_else(|| self.guarded_optional_class_heritage(node, expression))
                .or_else(|| self.origin_class(expression))
                .ok_or_else(|| self.refuse(expression, "unresolved class heritage"))?;
            let lexical_heritage = matches!(
                expression.kind(),
                SyntaxKind::Identifier | SyntaxKind::ThisKeyword
            ) || (expression.kind() == SyntaxKind::PropertyAccessExpression
                && (self.module_namespace(expression.expression())
                    || self.commonjs_namespace_alias(expression.expression())));
            if self.classes.definitions[index].node.is_nil()
                && node_streams::is_class(&self.classes.definitions[index].name)
            {
                return self.class_ref(index, expression, None).map(Some);
            }
            if !lexical_heritage {
                // The layout is fixed by the exact constructor identity above,
                // but JavaScript still evaluates an effectful heritage once at
                // class definition time. Retain that evaluation and require the
                // produced constructor to match the statically selected class.
                let target = Type::Classval {
                    class_name: self.classes.definitions[index].name.clone(),
                };
                return Ok(Some(self.expected_expression(expression, target)?));
            }
            if !self.classes.definitions[index].node.is_nil() {
                // A declaration's heritage only reads its lexical identity;
                // defining an unused subclass must not demand its base body.
                let symbol = self.symbol(expression);
                if self.classes.symbols.get(&symbol).copied() == Some(index)
                    && let Some(token) = self.classes.definitions[index].token.clone()
                {
                    let class = self.class_ref(index, expression, None)?;
                    let ty = class.ty();
                    return Ok(Some(Expr::Sequence {
                        stmts: vec![Stmt::Expression {
                            expr: self.read_class_token(&token, expression),
                            loc: self.loc(expression),
                        }],
                        result: Box::new(class),
                        r#type: ty,
                        loc: self.loc(expression),
                    }));
                }
                let value = self.expression(expression)?;
                if !matches!(value.ty(), Type::Classval { .. }) {
                    if self.proven_commonjs_class_heritage(expression, index)
                        || self.assigned_class_heritage(expression) == Some(index)
                        || self.origin_class(expression) == Some(index)
                    {
                        let target = Type::Classval {
                            class_name: self.classes.definitions[index].name.clone(),
                        };
                        return Ok(Some(self.coerce(value, target, expression)?));
                    }
                    return Err(self.refuse(expression, "class heritage may be undefined"));
                }
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    pub(super) fn read_class_token(&self, token: &Local, site: Node) -> Expr {
        Expr::VarRef {
            local_id: token.id.clone(),
            r#type: Type::F64,
            loc: self.loc(site),
        }
    }

    /// `this` in a static method called through an untyped class value. The
    /// receiver can be any subclass, so `new this()` constructs the live one.
    fn live_class_receiver(&mut self, callee: Node) -> bool {
        callee.kind() == SyntaxKind::ThisKeyword
            && self
                .instance_this
                .as_ref()
                .is_some_and(|receiver| receiver.r#type == Type::Dyn)
            && self.class_symbol(callee).is_some()
    }

    // A wrapper's callable adapter converts primitives but has no [[Construct]].
    // Only follow immutable bindings back to the standard library declaration.
    fn boxed_constructor_alias(&mut self, callee: Node) -> Option<&'static str> {
        let mut value = primitives::primitive_source(callee);
        let mut seen = HashSet::new();
        while value.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(value);
            if !seen.insert(symbol) {
                break;
            }
            if let Some(name) = ["Number", "String", "Boolean"]
                .into_iter()
                .find(|name| self.primitive_symbol(symbol, name, None))
            {
                return Some(name);
            }
            value = self.const_initializer(symbol)?;
        }
        None
    }

    pub(in crate::frontend) fn class_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let Some(index) = self.class_symbol(node.expression()) else {
            if let Some(name) = self.boxed_constructor_alias(node.expression()) {
                // Read the lexical cell before any argument, including its TDZ check.
                let callee = self.expression(node.expression())?;
                let index = self.boxed_class(name);
                let result = self.boxed_new(node, index, name)?;
                return Ok(Some(Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: callee,
                        loc: self.loc(node.expression()),
                    }],
                    r#type: result.ty(),
                    result: Box::new(result),
                    loc: self.loc(node),
                }));
            }
            return self.union_class_new(node);
        };
        if self.live_class_receiver(node.expression()) {
            return Ok(None);
        }
        if let Some(name) = boxed::kind(&self.classes.definitions[index].name) {
            return self.boxed_new(node, index, name).map(Some);
        }
        if self.classes.definitions[index].name == weak_sets::CLASS {
            return self.weak_set_new(node, index).map(Some);
        }
        if self.classes.definitions[index].name == weak_maps::CLASS {
            if !node.arguments().is_empty() {
                return Err(self.refuse(node, "WeakMap constructor iterables are not ported"));
            }
            self.request_constructor(index)?;
            return Ok(Some(Expr::New {
                class_name: weak_maps::CLASS.into(),
                args: vec![],
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].name == async_context::CLASS {
            if !node.arguments().is_empty() {
                return Err(
                    self.refuse(node, "AsyncLocalStorage constructor options are not ported")
                );
            }
            self.request_constructor(index)?;
            return Ok(Some(Expr::New {
                class_name: async_context::CLASS.into(),
                args: vec![],
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index]
            .name
            .starts_with("native_builtin_Text")
        {
            let decoder = self.classes.definitions[index]
                .name
                .ends_with("TextDecoder");
            let args = node.arguments().into_iter().collect::<Vec<_>>();
            if decoder && args.len() > 2 {
                return Err(self.refuse(
                    node,
                    "text codec constructor arguments/options are not ported",
                ));
            }
            let mut dynamic_encoding = None;
            let encoding = if decoder && let Some(label) = args.first() {
                let label = primitives::primitive_source(*label);
                if label.kind() == SyntaxKind::StringLiteral {
                    codecs::text_decoder_encoding(label.text()).ok_or_else(|| {
                        self.refuse(label, "TextDecoder encoding label is not recognized")
                    })?
                } else if parameter_abi::is_javascript(node) {
                    let value = self.expected_expression(label, Type::Dyn)?;
                    dynamic_encoding = Some(Expr::LibCall {
                        r#fn: "web.textDecoderLabel".into(),
                        args: vec![value],
                        r#type: Type::F64,
                        loc: self.loc(label),
                    });
                    -1.0
                } else {
                    return Err(self.refuse(
                        label,
                        "native TextDecoder requires a represented literal encoding label",
                    ));
                }
            } else {
                -1.0
            };
            let mut fatal = false;
            let mut ignore_bom = false;
            if decoder && let Some(options) = args.get(1) {
                let options = primitives::primitive_source(*options);
                if options.kind() != SyntaxKind::ObjectLiteralExpression {
                    return Err(
                        self.refuse(options, "TextDecoder options must be an object literal")
                    );
                }
                for property in options.properties() {
                    if property.kind() != SyntaxKind::PropertyAssignment {
                        return Err(self.refuse(
                            property,
                            "TextDecoder options require named literal properties",
                        ));
                    }
                    let value = primitives::primitive_source(property.initializer());
                    let boolean = match value.kind() {
                        SyntaxKind::TrueKeyword => true,
                        SyntaxKind::FalseKeyword => false,
                        SyntaxKind::PrefixUnaryExpression
                            if value.operator() == SyntaxKind::ExclamationToken
                                && value.operand().kind() == SyntaxKind::NumericLiteral
                                && matches!(value.operand().text(), "0" | "1") =>
                        {
                            value.operand().text() == "0"
                        }
                        _ => {
                            return Err(
                                self.refuse(value, "TextDecoder options require boolean literals")
                            );
                        }
                    };
                    match property.name().text() {
                        "fatal" => fatal = boolean,
                        "ignoreBOM" => ignore_bom = boolean,
                        _ => {
                            return Err(self.refuse(property, "TextDecoder option is not ported"));
                        }
                    }
                }
            }
            if decoder && (encoding >= 0.0 || dynamic_encoding.is_some()) && fatal {
                return Err(self.refuse(node, "fatal legacy TextDecoder decoding is not ported"));
            }
            if decoder && (encoding >= 0.0 || dynamic_encoding.is_some()) && ignore_bom {
                return Err(self.refuse(
                    node,
                    "TextDecoder ignoreBOM=true is not ported for legacy encodings",
                ));
            }
            self.request_constructor(index)?;
            let value = Expr::New {
                class_name: self.classes.definitions[index].name.clone(),
                args: if decoder {
                    vec![
                        Expr::BoolLit {
                            value: fatal,
                            r#type: Type::Bool,
                            loc: self.loc(node),
                        },
                        dynamic_encoding.unwrap_or_else(|| Expr::NumLit {
                            value: encoding,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        }),
                        Expr::BoolLit {
                            value: ignore_bom,
                            r#type: Type::Bool,
                            loc: self.loc(node),
                        },
                    ]
                } else {
                    vec![]
                },
                r#type: self.classes.object(index),
                loc: self.loc(node),
            };
            if decoder || args.is_empty() {
                return Ok(Some(value));
            }
            let mut stmts = Vec::with_capacity(args.len());
            for argument in args {
                if argument.kind() == SyntaxKind::SpreadElement {
                    return Err(self.refuse(
                        argument,
                        "TextEncoder ignored arguments do not support spread evaluation",
                    ));
                }
                stmts.push(Stmt::Expression {
                    expr: self.expression(argument)?,
                    loc: self.loc(argument),
                });
            }
            let r#type = value.ty();
            return Ok(Some(Expr::Sequence {
                stmts,
                result: Box::new(value),
                r#type,
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].name == "%DOMException" {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if arguments.len() > 2 {
                return Err(self.refuse(node, "DOMException accepts message and name"));
            }
            let message = arguments
                .first()
                .map(|argument| self.expression(*argument))
                .transpose()?;
            let message = self.message_value(message, node)?;
            let name = match arguments.get(1).copied() {
                None => Expr::StrLit {
                    value: "Error".into(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                Some(argument) => {
                    let value = self.expression(argument)?;
                    if value.ty() == Type::Undefined {
                        Expr::StrLit {
                            value: "Error".into(),
                            r#type: Type::String,
                            loc: self.loc(argument),
                        }
                    } else {
                        self.message_value(Some(value), argument)?
                    }
                }
            };
            return Ok(Some(Expr::LibCall {
                r#fn: "error.domException".into(),
                args: vec![message, name],
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].name == "%SuppressedError" {
            let mut args = Vec::new();
            for arg in node.arguments() {
                if arg.kind() == SyntaxKind::SpreadElement || args.len() >= 3 {
                    return Err(self.refuse(
                        node,
                        "SuppressedError accepts two errors and an optional message",
                    ));
                }
                args.push(self.expected_expression(arg, Type::Dyn)?);
            }
            return Ok(Some(Expr::LibCall {
                r#fn: "error.suppressed".into(),
                args,
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].name == "%AggregateError" {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if arguments.is_empty() || arguments.len() > 3 {
                return Err(self.refuse(
                    node,
                    "AggregateError accepts errors, optional message and optional cause options",
                ));
            }
            let errors = self.expected_expression(arguments[0], Type::Dyn)?;
            let message = arguments
                .get(1)
                .map(|argument| self.expression(*argument))
                .transpose()?;
            let message = self.message_value(message, node)?;
            let options = arguments
                .get(2)
                .map(|argument| self.expected_expression(*argument, Type::Dyn))
                .transpose()?;
            return Ok(Some(Expr::LibCall {
                r#fn: "error.aggregate".into(),
                args: std::iter::once(errors)
                    .chain(std::iter::once(message))
                    .chain(options)
                    .collect(),
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        let options = constructors::option_count(&self.classes.definitions[index].name);
        if options != 0
            || matches!(
                self.classes.definitions[index].name.as_str(),
                node_console::CLASS | event_emitters::CLASS
            )
        {
            self.request_constructor(index)?;
            let mut statements = Vec::new();
            let mut args = Vec::new();
            for argument in node.arguments() {
                if argument.kind() == SyntaxKind::SpreadElement {
                    return Err(self.refuse(
                        argument,
                        "native stream constructor argument spreads are not ported",
                    ));
                }
                if args.len() < options {
                    args.push(self.expected_expression(argument, Type::Dyn)?);
                    continue;
                }
                statements.push(Stmt::Expression {
                    expr: self.expression(argument)?,
                    loc: self.loc(argument),
                });
            }
            while args.len() < options {
                args.push(self.undefined_value(node)?);
            }
            let value = Expr::New {
                class_name: self.classes.definitions[index].name.clone(),
                args,
                r#type: self.classes.object(index),
                loc: self.loc(node),
            };
            if statements.is_empty() {
                return Ok(Some(value));
            }
            let r#type = value.ty();
            return Ok(Some(Expr::Sequence {
                stmts: statements,
                result: Box::new(value),
                r#type,
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].name == dom_events::CLASS {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if arguments.is_empty()
                || arguments.len() > 2
                || arguments
                    .iter()
                    .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
            {
                return Err(self.refuse(
                    node,
                    "native Event requires a type and optional init object",
                ));
            }
            let name = self.expected_expression(arguments[0], Type::String)?;
            let options = if let Some(argument) = arguments.get(1) {
                self.expected_expression(*argument, Type::Dyn)?
            } else {
                self.coerce(
                    Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: self.loc(node),
                    },
                    Type::Dyn,
                    node,
                )?
            };
            self.request_constructor(index)?;
            return Ok(Some(Expr::LibCall {
                r#fn: "dom.eventNew".into(),
                args: vec![name, options],
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].name == dom_events::TARGET_CLASS {
            if !node.arguments().is_empty() {
                return Err(self.refuse(
                    node,
                    "native EventTarget constructor arguments are not ported",
                ));
            }
            self.request_constructor(index)?;
            return Ok(Some(Expr::New {
                class_name: dom_events::TARGET_CLASS.into(),
                args: vec![],
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if self.classes.definitions[index].node.is_nil() {
            let (message, options) = self.error_message(node)?;
            return Ok(Some(Expr::LibCall {
                r#fn: "error.new".into(),
                args: std::iter::once(message).chain(options).collect(),
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        let callee = self.expression(node.expression())?;
        let inferred = self.classes.definitions[index].name.clone();
        // Imports from CommonJS/UMD packages retain an owning dynamic (or
        // undefined-aware union) value even when the checker can prove the
        // concrete constructor declaration. Install a checked Classval view
        // over that same value instead of replacing it with a static
        // ClassRef: class factories and module caches must keep their runtime
        // identity, while an absent or different export still fails at `new`.
        let callee = match callee.ty() {
            Type::Dyn => self.coerce(
                callee,
                Type::Classval {
                    class_name: inferred.clone(),
                },
                node.expression(),
            )?,
            Type::Union { union_id }
                if self.unions[union_id].arms.iter().any(|arm| {
                    *arm == (Type::Classval {
                        class_name: inferred.clone(),
                    })
                }) =>
            {
                self.coerce(
                    callee,
                    Type::Classval {
                        class_name: inferred.clone(),
                    },
                    node.expression(),
                )?
            }
            _ => callee,
        };
        let Type::Classval { class_name } = callee.ty() else {
            return Err(self.refuse(
                node,
                &format!(
                    "constructor value may be undefined or has a different identity (callee {:?}, inferred {inferred})",
                    callee.ty()
                ),
            ));
        };
        if !self.classes.subclass(&class_name, &inferred) {
            return Err(self.refuse(
                node,
                &format!(
                    "constructor value may be undefined or has a different identity (callee {class_name} {:?}, inferred {inferred} {:?})",
                    self.classes.definitions.iter().find(|d| d.name == class_name).map(|d| (d.file.clone(), d.node.pos())),
                    self.classes.definitions.iter().find(|d| d.name == inferred).map(|d| (d.file.clone(), d.node.pos())),
                ),
            ));
        }
        // A static method specialized for an inherited receiver can return a
        // more specific constructor than the checker sees at the call site.
        let index = self
            .classes
            .definitions
            .iter()
            .position(|class| class.name == class_name)
            .ok_or_else(|| self.refuse(node, "constructor identity has no native class"))?;
        let params = self.request_constructor(index)?;
        let types = params
            .into_iter()
            .skip(1)
            .map(|p| p.r#type)
            .collect::<Vec<_>>();
        let constructor = self.classes.definitions[index]
            .node
            .members()
            .into_iter()
            .find(|member| member.kind() == SyntaxKind::Constructor);
        // A base JavaScript constructor may return any object, including
        // a callable. Keep that result erased until its use site.
        let result_type = if self.classes.definitions[index].base.is_none()
            && constructor.is_some_and(|ctor| {
                parameter_abi::is_javascript(ctor) && constructors::has_value_return(ctor.body())
            }) {
            Type::Dyn
        } else {
            self.classes.object(index)
        };
        let constructor_rest = self.constructor_takes_rest(index);
        let supplied = node.arguments().into_iter().collect::<Vec<_>>();
        if !constructor_rest
            && constructor.is_some()
            && supplied.len() > types.len()
            && !supplied
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            // Capture the constructor and fixed arguments before evaluating the
            // surplus expressions. An explicit constructor without `arguments`
            // or a rest parameter cannot observe their values, but their effects
            // and exceptions precede instance allocation and constructor entry.
            let mut stmts = Vec::new();
            let callee_local = self.construction_local(callee.ty(), false);
            stmts.push(Stmt::VarDecl {
                local_id: callee_local.id.clone(),
                init: callee,
                loc: self.loc(node),
            });
            let mut args = Vec::with_capacity(types.len());
            for (argument, ty) in supplied.iter().zip(&types) {
                let value = self.expected_call_argument(*argument, ty.clone(), true)?;
                let local = self.construction_local(value.ty(), false);
                stmts.push(Stmt::VarDecl {
                    local_id: local.id.clone(),
                    init: value,
                    loc: self.loc(*argument),
                });
                args.push(self.construction_read(&local, *argument));
            }
            for argument in supplied.iter().skip(types.len()) {
                stmts.push(Stmt::Expression {
                    expr: self.expression(*argument)?,
                    loc: self.loc(*argument),
                });
            }
            let result = result_type;
            return Ok(Some(Expr::Sequence {
                stmts,
                result: Box::new(Expr::NewValue {
                    callee: Box::new(self.construction_read(&callee_local, node)),
                    args,
                    r#type: result.clone(),
                    loc: self.loc(node),
                }),
                r#type: result,
                loc: self.loc(node),
            }));
        }
        let args = if constructor_rest {
            self.rest_method_arguments(node, &types, true)?
        } else {
            self.method_arguments(node, &types)?
        };
        let result = result_type;
        Ok(Some(Expr::NewValue {
            callee: Box::new(callee),
            args,
            r#type: result,
            loc: self.loc(node),
        }))
    }

    fn union_class_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let checked = self.checker.get_type_at_location(node.expression());
        if !self.checker.ty(checked).flags.intersects(TypeFlags::UNION) {
            return Ok(None);
        }
        let callee = self.expression(node.expression())?;
        let union_id = match callee.ty() {
            Type::Union { union_id } => union_id,
            // A record can store the property in an erased slot even when the
            // checker knows its finite set of possible constructors.
            Type::Dyn
                if matches!(
                    node.expression().kind(),
                    SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
                ) =>
            {
                let Some(Type::Union { union_id }) = self.type_id(checked) else {
                    return Ok(None);
                };
                union_id
            }
            _ => return Ok(None),
        };
        let arms = self.unions[union_id].arms.clone();
        if arms.len() < 2 || !arms.iter().all(|arm| matches!(arm, Type::Classval { .. })) {
            return Ok(None);
        }
        let checked_result = self.checker.get_type_at_location(node);
        let result = match self.ty(node) {
            Ok(result @ Type::Object { .. }) => result,
            Err(error)
                if self
                    .checker
                    .ty(checked_result)
                    .flags
                    .intersects(TypeFlags::UNION) =>
            {
                let result_arms = self.checker.ty(checked_result).types().to_vec();
                let mut instances = Vec::new();
                for source in result_arms {
                    let Some(Type::Object { class_name }) = self.type_id(source) else {
                        return Err(error);
                    };
                    instances.push(class_name);
                }
                if instances.len() != arms.len() || !arms.iter().all(|arm| {
                    matches!(arm, Type::Classval { class_name } if instances.contains(class_name))
                }) {
                    return Err(error);
                }
                Type::Dyn
            }
            // `new (native ? NativeCrc32 : Crc32Js)()` (@smithy/core): the
            // checker merges the instance shapes, and each instance keeps its
            // own class identity erased.
            _ if parameter_abi::is_javascript(node) => Type::Dyn,
            _ => {
                return Err(self.refuse(
                    node,
                    "constructor union requires represented native instances",
                ));
            }
        };
        let mut classes = Vec::new();
        let mut common: Option<Vec<Type>> = None;
        for arm in &arms {
            let Type::Classval { class_name } = arm else {
                unreachable!()
            };
            let index = self
                .classes
                .definitions
                .iter()
                .position(|d| d.name == *class_name)
                .ok_or_else(|| {
                    self.refuse(node, "constructor union has no native class identity")
                })?;
            self.resolve_class(index)?;
            if let Type::Object { class_name: parent } = &result
                && !self.classes.subclass(class_name, parent)
            {
                return Err(self.refuse(
                    node,
                    "constructor union instances need a shared native class hierarchy",
                ));
            }
            let params = self
                .request_constructor(index)?
                .into_iter()
                .skip(1)
                .map(|param| param.r#type)
                .collect::<Vec<_>>();
            if let Some(expected) = &common {
                let (shorter, longer) = if params.len() < expected.len() {
                    (&params, expected)
                } else {
                    (expected, &params)
                };
                if shorter.iter().ne(longer.iter().take(shorter.len()))
                    || longer.iter().skip(shorter.len()).any(|ty| {
                        *ty != Type::Dyn && !matches!(ty, Type::Union { union_id } if self.unions[*union_id].arms.contains(&Type::Undefined))
                    })
                {
                    return Err(self.refuse(node, "constructor union argument contracts differ"));
                }
            }
            if common
                .as_ref()
                .is_none_or(|expected| params.len() > expected.len())
            {
                common = Some(params.clone());
            }
            classes.push((index, params.len()));
        }
        let params = common.unwrap();
        let arguments = self.method_arguments(node, &params)?;
        // Keep a dynamic property value intact until after argument evaluation:
        // JavaScript evaluates arguments before checking constructibility.
        let (callee, dynamic) = match callee {
            Expr::DynCheck { value, r#type, .. } if r#type == (Type::Union { union_id }) => {
                (*value, true)
            }
            value if value.ty() == Type::Dyn => (value, true),
            value => (value, false),
        };
        let mut helper_types = vec![callee.ty()];
        helper_types.extend(params);
        let mut helper = helpers::Helper::new(
            "class_union_new",
            helper_types,
            result.clone(),
            self.loc(node),
        );
        let constructor = helper.param(0);
        let selected_value = if dynamic {
            Expr::DynCheck {
                value: Box::new(helper.read(&constructor)),
                r#type: Type::Union { union_id },
                loc: helper.loc(),
            }
        } else {
            helper.read(&constructor)
        };
        for (tag, (arm, (index, arity))) in arms.iter().zip(classes).enumerate() {
            let selected = Expr::UnionNarrow {
                union_id: format!("u{union_id}"),
                tag,
                value: Box::new(selected_value.clone()),
                r#type: arm.clone(),
                loc: helper.loc(),
            };
            let values = (1..=arity).map(|i| helper.read(&helper.param(i))).collect();
            let instance = Expr::NewValue {
                callee: Box::new(selected),
                args: values,
                r#type: self.classes.object(index),
                loc: helper.loc(),
            };
            let instance = self.coerce(instance, result.clone(), node)?;
            let ret = Stmt::Return {
                value: Some(instance),
                loc: helper.loc(),
            };
            if tag + 1 == arms.len() {
                helper.function.body.push(ret);
            } else {
                helper.function.body.push(Stmt::If {
                    cond: Expr::UnionIsTag {
                        union_id: format!("u{union_id}"),
                        tag,
                        value: Box::new(selected_value.clone()),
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
        let mut args = vec![callee];
        args.extend(arguments);
        Ok(Some(Expr::Call {
            callee: self.install_helper(helper.function),
            args,
            r#type: result,
            loc: self.loc(node),
        }))
    }

    pub(super) fn error_message(&mut self, node: Node) -> Result<(Expr, Option<Expr>), String> {
        // JavaScript ignores arguments after the options object
        // (`new Error('Token %s not found', tkn, start)` in redeyed); they
        // are still evaluated, after the options, in source order.
        let extra = node.arguments().len() > 2 && parameter_abi::is_javascript(node);
        if node.arguments().len() > 2 && !extra {
            return Err(self.refuse(node, "Error accepts message and optional cause options"));
        }
        let mut arguments = node.arguments().into_iter();
        let value = arguments.next().map(|n| self.expression(n)).transpose()?;
        let message = self.message_value(value, node)?;
        let options = arguments
            .next()
            .map(|argument| self.expected_expression(argument, Type::Dyn))
            .transpose()?;
        if extra && let Some(options) = options {
            let local = self.construction_local(Type::Dyn, false);
            let mut stmts = vec![Stmt::VarDecl {
                local_id: local.id.clone(),
                init: options,
                loc: self.loc(node),
            }];
            for argument in arguments {
                let value = self.expression(argument)?;
                stmts.push(Stmt::Expression {
                    expr: value,
                    loc: self.loc(argument),
                });
            }
            let options = Expr::Sequence {
                stmts,
                result: Box::new(self.construction_read(&local, node)),
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            return Ok((message, Some(options)));
        }
        Ok((message, options))
    }
    pub(super) fn message_value(
        &mut self,
        value: Option<Expr>,
        node: Node,
    ) -> Result<Expr, String> {
        let empty = || Expr::StrLit {
            value: String::new(),
            r#type: Type::String,
            loc: self.loc(node),
        };
        match value {
            None
            | Some(Expr::UnitLit {
                r#type: Type::Undefined,
                ..
            }) => Ok(empty()),
            Some(value) if value.ty() == Type::String => Ok(value),
            Some(value) if value.ty() == Type::Dyn => {
                let mut helper = helpers::Helper::new(
                    "dynamic_error_message",
                    vec![Type::Dyn],
                    Type::String,
                    self.loc(node),
                );
                let incoming = helper.read(&helper.param(0));
                helper.function.body.push(Stmt::Return {
                    value: Some(Expr::Ternary {
                        cond: Box::new(Expr::DynTest {
                            value: Box::new(incoming.clone()),
                            test: "undefined".into(),
                            negated: false,
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        }),
                        then: Box::new(empty()),
                        else_: Box::new(Expr::LibCall {
                            r#fn: "dyn.stringConstructor".into(),
                            args: vec![incoming],
                            r#type: Type::String,
                            loc: helper.loc(),
                        }),
                        r#type: Type::String,
                        loc: helper.loc(),
                    }),
                    loc: helper.loc(),
                });
                Ok(Expr::Call {
                    callee: self.install_helper(helper.function),
                    args: vec![value],
                    r#type: Type::String,
                    loc: self.loc(node),
                })
            }
            Some(value) => {
                let Type::Union { union_id } = value.ty() else {
                    return Err(self.refuse(node, "Error message string conversion is not ported"));
                };
                let arms = &self.unions[union_id].arms;
                if arms.len() != 2
                    || !arms.contains(&Type::String)
                    || !arms.contains(&Type::Undefined)
                {
                    return Err(self.refuse(node, "Error message type is not ported"));
                }
                let mut helper = helpers::Helper::new(
                    "error_message",
                    vec![value.ty()],
                    Type::String,
                    self.loc(node),
                );
                let tag = arms.iter().position(|a| *a == Type::String).unwrap();
                helper.function.body.push(Stmt::Return {
                    value: Some(Expr::Ternary {
                        cond: Box::new(Expr::UnionIsTag {
                            union_id: format!("u{union_id}"),
                            tag,
                            negated: false,
                            value: Box::new(helper.read(&helper.param(0))),
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        }),
                        then: Box::new(Expr::UnionNarrow {
                            union_id: format!("u{union_id}"),
                            tag,
                            value: Box::new(helper.read(&helper.param(0))),
                            r#type: Type::String,
                            loc: helper.loc(),
                        }),
                        else_: Box::new(empty()),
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
    }

    pub(in crate::frontend) fn static_initializer_this(&self, node: Node) -> Option<Expr> {
        let mut ancestor = node.parent();
        while !ancestor.is_nil() && ancestor.kind() != SyntaxKind::SourceFile {
            if matches!(
                ancestor.kind(),
                SyntaxKind::FunctionExpression
                    | SyntaxKind::FunctionDeclaration
                    | SyntaxKind::MethodDeclaration
                    | SyntaxKind::GetAccessor
                    | SyntaxKind::SetAccessor
            ) {
                return None;
            }
            if ancestor.kind() == SyntaxKind::PropertyDeclaration
                && ancestor.modifier_flags().intersects(ModifierFlags::STATIC)
                && let Some(definition) = self
                    .classes
                    .definitions
                    .iter()
                    .find(|definition| definition.node == ancestor.parent())
            {
                return Some(Expr::ClassRef {
                    class_name: definition.name.clone(),
                    r#type: Type::Classval {
                        class_name: definition.name.clone(),
                    },
                    loc: self.loc(node),
                });
            }
            ancestor = ancestor.parent();
        }
        None
    }

    pub(in crate::frontend) fn this_expression(&mut self, node: Node) -> Result<Expr, String> {
        if self.instance_this.is_none()
            && let Some(value) = self.static_initializer_this(node)
        {
            return Ok(value);
        }
        if self.instance_this.is_none()
            && self.return_type.is_none()
            && let Some(value) = self.commonjs_this(node)
        {
            return Ok(value);
        }
        let local = self.instance_this.as_ref().ok_or_else(|| {
            self.refuse(
                node,
                "this before super or outside a represented instance body is not ported",
            )
        })?;
        Ok(Expr::VarRef {
            local_id: local.id.clone(),
            r#type: local.r#type.clone(),
            loc: self.loc(node),
        })
    }

    /// `new.target` in a class constructor: the class of the new instance.
    /// Members that are never constructed read undefined.
    pub(in crate::frontend) fn new_target(&mut self, node: Node) -> Result<Expr, String> {
        let mut nested = false;
        let mut owner = node.parent();
        while !owner.is_nil() {
            match owner.kind() {
                SyntaxKind::ArrowFunction => nested = true,
                SyntaxKind::Constructor
                | SyntaxKind::MethodDeclaration
                | SyntaxKind::GetAccessor
                | SyntaxKind::SetAccessor
                | SyntaxKind::PropertyDeclaration
                | SyntaxKind::ClassStaticBlockDeclaration
                | SyntaxKind::FunctionDeclaration
                | SyntaxKind::FunctionExpression => break,
                _ => {}
            }
            owner = owner.parent();
        }
        if matches!(
            owner.kind(),
            SyntaxKind::MethodDeclaration
                | SyntaxKind::GetAccessor
                | SyntaxKind::SetAccessor
                | SyntaxKind::PropertyDeclaration
                | SyntaxKind::ClassStaticBlockDeclaration
        ) {
            let undefined = Expr::UnitLit {
                unit: "undefined",
                r#type: Type::Undefined,
                loc: self.loc(node),
            };
            return self.coerce(undefined, Type::Dyn, node);
        }
        // The instance exists before `super()` returns; only `this` does not.
        let instance = match &self.instance_this {
            Some(local) => Some(local.clone()),
            None if !nested => self
                .locals
                .first()
                .filter(|local| local.id == "p0")
                .cloned(),
            None => None,
        };
        let instance = (owner.kind() == SyntaxKind::Constructor)
            .then_some(instance)
            .flatten()
            .filter(|local| matches!(local.r#type, Type::Object { .. }))
            .ok_or_else(|| self.refuse(node, "new.target needs a class constructor"))?;
        let instance = Expr::VarRef {
            local_id: instance.id,
            r#type: instance.r#type,
            loc: self.loc(node),
        };
        let instance = self.coerce(instance, Type::Dyn, node)?;
        let key = Expr::StrLit {
            value: "constructor".into(),
            r#type: Type::String,
            loc: self.loc(node),
        };
        Ok(self.dynamic_get(node, instance, key))
    }

    /// `typeof node.parentNode.invalidateSelectorCacheRecursively` (Recker's
    /// HTML parser): a native class instance whose class declares a concrete
    /// prototype method, with no data field or accessor of that name on it or
    /// any subclass, always answers "function". The receiver still evaluates.
    pub(in crate::frontend) fn class_method_typeof(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let member = primitives::primitive_source(node.expression());
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !member.question_dot_token().is_nil()
            || member.expression().kind() == SyntaxKind::SuperKeyword
            || member.name().kind() != SyntaxKind::Identifier
        {
            return Ok(None);
        }
        let Some(Type::Object { class_name }) = self.ty(member.expression()).ok() else {
            return Ok(None);
        };
        let field = member.name().text().to_string();
        let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|d| d.name == class_name)
        else {
            return Ok(None);
        };
        let Some((_, method)) = self.classes.method(index, &field) else {
            return Ok(None);
        };
        if method.body().is_nil() {
            return Ok(None);
        }
        let shadowed = self
            .classes
            .definitions
            .iter()
            .enumerate()
            .any(|(other, definition)| {
                (definition.name == class_name
                    || self.classes.subclass(&definition.name, &class_name))
                    && (self.field_type(&definition.name, &field).is_some()
                        || self.classes.accessor(other, &field).is_some()
                        || self
                            .classes
                            .method(other, &field)
                            .is_some_and(|(_, method)| method.body().is_nil())
                        || (matches!(
                            definition.node.kind(),
                            SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                        ) && definition.node.members().into_iter().any(|member| {
                            member.kind() == SyntaxKind::PropertyDeclaration
                                && !member.name().is_nil()
                                && member.name().text() == field
                        })))
            });
        if shadowed {
            return Ok(None);
        }
        let receiver = self.expression(member.expression())?;
        if !matches!(receiver.ty(), Type::Object { .. }) {
            return Ok(None);
        }
        let loc = self.loc(node);
        Ok(Some(Expr::Sequence {
            stmts: vec![Stmt::Expression {
                expr: receiver,
                loc: loc.clone(),
            }],
            result: Box::new(Expr::StrLit {
                value: "function".into(),
                r#type: Type::String,
                loc: loc.clone(),
            }),
            r#type: Type::String,
            loc,
        }))
    }

    pub(in crate::frontend) fn field_type(&self, class: &str, field: &str) -> Option<Type> {
        self.classes
            .layouts
            .iter()
            .flatten()
            .find(|c| c.name == class)?
            .fields
            .iter()
            .find(|f| f.name == field)
            .map(|f| f.r#type.clone())
    }

    pub(in crate::frontend) fn ensure_contract_field(
        &mut self,
        class_name: &str,
        field: &str,
        site: Node,
    ) -> Result<Option<Type>, String> {
        if let Some(ty) = self.field_type(class_name, field) {
            return Ok(Some(ty));
        }
        // The runtime owns the entire builtin Error header. A field found on
        // a subclass cannot be promoted into that header. Optional access
        // through Error must look it up on the actual receiver instead.
        if ir::builtin_error_class(class_name) {
            return Ok(None);
        }
        let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == class_name)
        else {
            return Ok(None);
        };
        // `this.cursor += 1` over `set cursor(value)` runs the accessor.
        if self.classes.accessor(index, field).is_some() {
            return Ok(None);
        }
        let definition = self.classes.definitions[index].node;
        let contract = self
            .class_contract(definition)
            .and_then(|hint| hint.fields.iter().find(|(name, _)| name == field))
            .and_then(|(_, ty)| ty.clone());
        let descendant = if contract.is_none() {
            let descendants = self
                .classes
                .definitions
                .iter()
                .enumerate()
                .filter(|(descendant, definition)| {
                    *descendant != index && self.classes.subclass(&definition.name, class_name)
                })
                .map(|(descendant, _)| descendant)
                .collect::<Vec<_>>();
            let mut common = None;
            for descendant in descendants {
                self.layout_class(descendant)?;
                let Some(candidate) = self.classes.layouts[descendant]
                    .as_ref()
                    .and_then(|layout| layout.fields.iter().find(|slot| slot.name == field))
                    .map(|slot| slot.r#type.clone())
                else {
                    continue;
                };
                if common.as_ref().is_some_and(|ty| *ty != candidate) {
                    common = None;
                    break;
                }
                common = Some(candidate);
            }
            common
        } else {
            None
        };
        let inferred = if contract.is_none()
            && descendant.is_none()
            && !definition.is_nil()
            && parameter_abi::is_javascript(definition)
        {
            if self.classes.method(index, field).is_some() {
                return Err(self.refuse(
                    site,
                    "extracted JavaScript prototype method needs a native function identity",
                ));
            }
            // JavaScript can install a public own property through an alias or
            // helper object (`helper.target.on = fn`) rather than a direct
            // `this.on = fn` assignment. The checker still exposes the closed
            // property type at every typed read/write site. Materialize that
            // slot on the native class so dynamic alias writes and later
            // nominal reads share one instance store. Prototype methods and
            // accessors are resolved before this path and therefore cannot be
            // mistaken for injected data properties.
            self.ty(site).ok().filter(|ty| *ty != Type::Dyn)
        } else {
            None
        };
        let Some(target) = contract.or(descendant).or(inferred) else {
            return Ok(None);
        };
        if matches!(target, Type::Void | Type::Null | Type::Undefined) {
            return Err(self.refuse(site, "public class field has no native representation"));
        }
        self.layout_class(index)?;
        let mut arms = if let Type::Union { union_id } = target {
            self.unions[union_id].arms.clone()
        } else {
            vec![target]
        };
        arms.push(Type::Undefined);
        let storage = self.intern_union(arms).ok_or_else(|| {
            self.refuse(
                site,
                "public class field has no undefined storage representation",
            )
        })?;
        let descendants = self
            .classes
            .definitions
            .iter()
            .enumerate()
            .filter(|(_, definition)| self.classes.subclass(&definition.name, class_name))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let inherited_index = {
            let layout = self.classes.layouts[index]
                .as_mut()
                .expect("class layout was materialized");
            if let Some(position) = layout.fields.iter().position(|slot| slot.name == field) {
                if layout.fields[position].r#type != storage {
                    let existing = layout.fields[position].r#type.clone();
                    return Err(self.refuse(
                        site,
                        &format!(
                            "inherited class field layouts disagree: {class_name}.{field} has {:?}, requested {storage:?}",
                            existing
                        ),
                    ));
                }
                position
            } else {
                let position = layout.fields.len();
                layout.fields.push(ir::Field {
                    name: field.into(),
                    r#type: storage.clone(),
                });
                position
            }
        };
        for descendant in descendants {
            if descendant == index {
                continue;
            }
            let descendant_name = self.classes.definitions[descendant].name.clone();
            if let Some(layout) = self.classes.layouts[descendant].as_mut() {
                if let Some(existing) = layout.fields.iter().find(|slot| slot.name == field) {
                    if existing.r#type != storage {
                        let existing = existing.r#type.clone();
                        return Err(self.refuse(
                            site,
                            &format!(
                                "inherited class field layouts disagree: {}.{field} has {:?}, requested {storage:?}",
                                descendant_name, existing
                            ),
                        ));
                    }
                } else {
                    let position = inherited_index.min(layout.fields.len());
                    layout.fields.insert(
                        position,
                        ir::Field {
                            name: field.into(),
                            r#type: storage.clone(),
                        },
                    );
                }
            }
        }
        Ok(Some(storage))
    }

    pub(in crate::frontend) fn ensure_dynamic_class_field(
        &mut self,
        class_name: &str,
        field: &str,
        site: Node,
    ) -> Result<Type, String> {
        if ir::builtin_error_class(class_name) {
            return Err(self.refuse(site, "builtin Error properties require dynamic access"));
        }
        let index = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == class_name)
            .ok_or_else(|| self.refuse(site, "dynamic class field has no source class"))?;
        self.layout_class(index)?;
        let storage = self
            .intern_union(vec![Type::Dyn, Type::Undefined])
            .ok_or_else(|| self.refuse(site, "dynamic class field has no native storage"))?;
        let inherited_index = {
            let layout = self.classes.layouts[index]
                .as_mut()
                .expect("class layout was materialized");
            if let Some(position) = layout.fields.iter().position(|slot| slot.name == field) {
                position
            } else {
                let position = layout.fields.len();
                layout.fields.push(ir::Field {
                    name: field.into(),
                    r#type: storage.clone(),
                });
                position
            }
        };
        let descendants = self
            .classes
            .definitions
            .iter()
            .enumerate()
            .filter(|(descendant, definition)| {
                *descendant != index && self.classes.subclass(&definition.name, class_name)
            })
            .map(|(descendant, _)| descendant)
            .collect::<Vec<_>>();
        for descendant in descendants {
            if let Some(layout) = self.classes.layouts[descendant].as_mut()
                && !layout.fields.iter().any(|slot| slot.name == field)
            {
                let position = inherited_index.min(layout.fields.len());
                layout.fields.insert(
                    position,
                    ir::Field {
                        name: field.into(),
                        r#type: storage.clone(),
                    },
                );
            }
        }
        Ok(storage)
    }

    pub(in crate::frontend) fn class_index_get(
        &mut self,
        node: Node,
        obj: Expr,
    ) -> Result<Expr, String> {
        let Type::Object { class_name } = obj.ty() else {
            unreachable!()
        };
        // `core.regexes[format]` / `core.regexes['hostname']` (zod): an indexed
        // read from a module namespace reads its memoized export snapshot.
        if self.namespace_capsule(&obj.ty())
            && let Some(snapshot) = self.namespace_erased_value(obj.ty(), node.expression())?
        {
            let key = self.dynamic_read_key_expression(node.argument_expression())?;
            return Ok(self.dynamic_get(node, snapshot, key));
        }
        if class_name == weak_maps::CLASS
            || class_name == weak_sets::CLASS
            || class_name == async_context::CLASS
        {
            return Err(self.refuse(node, "builtin class indexed properties are not ported"));
        }
        let key = node.argument_expression();
        if self.byte_subclass_element(&class_name, key) {
            let receiver = self.coerce(obj, Type::Dyn, node)?;
            let key = self.dynamic_read_key_expression(key)?;
            return Ok(self.dynamic_get(node, receiver, key));
        }
        if self.class_symbol_key(key).is_some() {
            let obj = self.coerce(obj, Type::Dyn, node)?;
            let key = self.expression(key)?;
            return Ok(Expr::DynKeyGet {
                value: Box::new(obj),
                key: Box::new(key),
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if key.kind() != SyntaxKind::StringLiteral {
            // Computed class prototype reads share the property store used
            // by indexed writes and Object.defineProperty. Lower the owner
            // before the key and keep the result callable through aliases.
            let receiver = primitives::primitive_source(node.expression());
            if parameter_abi::is_javascript(node)
                && receiver.kind() == SyntaxKind::PropertyAccessExpression
                && receiver.name().text() == "prototype"
            {
                let owner = self.expression(receiver.expression())?;
                let owner = self.coerce(owner, Type::Dyn, receiver.expression())?;
                let prototype = self.dynamic_get(
                    receiver,
                    owner,
                    Expr::StrLit {
                        value: "prototype".into(),
                        r#type: Type::String,
                        loc: self.loc(receiver),
                    },
                );
                let key = self.dynamic_read_key_expression(key)?;
                return Ok(self.dynamic_get(node, prototype, key));
            }
            // `client[method.toLowerCase() as 'get'](url)` (Recker's MCP diff
            // tool): a computed method call on a class instance. Every
            // instance method the key could name gets its erased form, and the
            // callee is the live method bound to the instance, so the call
            // sees the same `this` as `obj[key](...)` in JavaScript.
            let parent = node.parent();
            if parent.kind() == SyntaxKind::CallExpression && parent.expression() == node {
                let mut names = Vec::new();
                let mut current = self.classes.definition_index_for_name(&class_name);
                while let Some(index) = current {
                    let class = self.classes.definitions[index].node;
                    if !class.is_nil() {
                        for member in class.members().into_iter() {
                            if member.kind() == SyntaxKind::MethodDeclaration
                                && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                                && matches!(
                                    member.name().kind(),
                                    SyntaxKind::Identifier | SyntaxKind::StringLiteral
                                )
                            {
                                let name = member.name().text().to_string();
                                if !names.contains(&name) {
                                    names.push(name);
                                }
                            }
                        }
                    }
                    current = self.classes.definitions[index].base;
                }
                for name in names {
                    let candidates = self.classes.dynamic_method_candidates_for_type(
                        &Type::Object {
                            class_name: class_name.clone(),
                        },
                        &name,
                        &self.unions,
                    );
                    for method in candidates {
                        if let Some(owner) = self.classes.definition_index_for_node(method.parent())
                            && let Err(error) = self.request_dynamic_method(owner, &name, method)
                            && !error.contains("erased generator, super, private, capturing or dynamically created prototype methods are not ported")
                        {
                            return Err(error);
                        }
                    }
                }
                let loc = self.loc(node);
                let receiver = self.coerce(obj, Type::Dyn, node)?;
                let mut stmts = Vec::new();
                let receiver = self.update_temp(receiver, &mut stmts, node);
                let key = self.expected_expression(key, Type::Dyn)?;
                let method = Expr::DynKeyGet {
                    value: Box::new(receiver.clone()),
                    key: Box::new(key),
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                };
                // V8's call printer: `client[missing] is not a function`.
                fn printed(node: Node) -> String {
                    let node = primitives::primitive_source(node);
                    match node.kind() {
                        SyntaxKind::Identifier | SyntaxKind::ThisKeyword => node.text().to_string(),
                        SyntaxKind::PropertyAccessExpression => {
                            format!("{}.{}", printed(node.expression()), node.name().text())
                        }
                        SyntaxKind::ElementAccessExpression => {
                            format!(
                                "{}[{}]",
                                printed(node.expression()),
                                printed(node.argument_expression())
                            )
                        }
                        SyntaxKind::CallExpression => {
                            format!("{}(...)", printed(node.expression()))
                        }
                        SyntaxKind::StringLiteral => format!("\"{}\"", node.text()),
                        SyntaxKind::NumericLiteral => node.text().to_string(),
                        _ => "(intermediate value)".into(),
                    }
                }
                let method = Expr::LibCall {
                    r#fn: "dyn.callableOrThrow".into(),
                    args: vec![
                        method,
                        Expr::StrLit {
                            value: printed(node),
                            r#type: Type::String,
                            loc: loc.clone(),
                        },
                    ],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                };
                return Ok(Expr::Sequence {
                    stmts,
                    result: Box::new(Expr::DynInvoke {
                        recv: Box::new(method),
                        method: "bind".into(),
                        callee_name: "bind".into(),
                        optional: false,
                        args: vec![receiver],
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    }),
                    r#type: Type::Dyn,
                    loc,
                });
            }
            if parameter_abi::is_javascript(node) {
                // `logger[level]` on a JavaScript instance whose constructor
                // installed computed own properties (OpenTelemetry's
                // DiagConsoleLogger): read the live property dynamically.
                let receiver = self.coerce(obj, Type::Dyn, node)?;
                let key = self.dynamic_read_key_expression(key)?;
                return Ok(self.dynamic_get(node, receiver, key));
            }
            return Err(self.refuse(
                node,
                "indexed class reads require a literal public data key",
            ));
        }
        let field = key.text().to_string();
        let ty = if let Some(ty) = self.field_type(&class_name, &field) {
            ty
        } else {
            let index = self
                .classes
                .definitions
                .iter()
                .position(|definition| definition.name == class_name);
            if let Some(index) = index {
                self.layout_class(index)?;
                if self.classes.accessor(index, &field).is_some()
                    || self.classes.method(index, &field).is_some()
                {
                    // `value["get:name"]` reads the same prototype member as a
                    // property access: resolve it on the live object.
                    let receiver = self.coerce(obj, Type::Dyn, node)?;
                    let key = self.dynamic_read_key_expression(key)?;
                    let value = self.dynamic_get(node, receiver, key);
                    return match self.ty(node) {
                        Ok(ty) if !parameter_abi::is_javascript(node) => {
                            self.coerce(value, ty, node)
                        }
                        _ => Ok(value),
                    };
                }
            }
            self.class_index_slot(&class_name, &field, node)?
        };
        let value = Expr::FieldGet {
            obj: Box::new(obj),
            class_name,
            field,
            r#type: ty,
            loc: self.loc(node),
        };
        if let Type::Union { union_id } = value.ty()
            && self.unions[union_id]
                .arms
                .iter()
                .any(|arm| matches!(arm, Type::Func { .. }))
        {
            return Err(self.refuse(
                node,
                "indexed nullable function fields need a retained call reference",
            ));
        }
        self.narrowed(value, node)
    }

    pub(in crate::frontend) fn class_get(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if node.name().kind() == SyntaxKind::PrivateIdentifier {
            return self.private_get(node).map(Some);
        }
        if node.question_dot_token().is_nil() && self.replaced_method_access(node) {
            self.request_replaced_method(node)?;
            let owner = self.expression(node.expression())?;
            let owner = self.coerce(owner, Type::Dyn, node.expression())?;
            let key = Expr::StrLit {
                value: node.name().text().into(),
                r#type: Type::String,
                loc: self.loc(node),
            };
            return Ok(Some(self.dynamic_get(node, owner, key)));
        }
        // Probe the type without lowering the receiver twice (calls can enqueue helpers).
        let stored = if node.expression().kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node.expression());
            if self.native_dynamic_values.contains(&symbol)
                && self.var_types.get(&symbol) == Some(&Type::Dyn)
                && parameter_abi::is_javascript(node)
                && node.question_dot_token().is_nil()
                && matches!(self.ty(node.expression()), Ok(Type::Object { .. }))
            {
                // A factory can return a decorated function in place of
                // its JSDoc class. Its reads must use the same live property
                // store as its writes, even for known instance field names.
                let owner = self.expression(node.expression())?;
                let key = Expr::StrLit {
                    value: node.name().text().into(),
                    r#type: Type::String,
                    loc: self.loc(node),
                };
                return Ok(Some(self.dynamic_get(node, owner, key)));
            }
            self.bindings
                .get(&symbol)
                .or_else(|| self.module_bindings.get(&symbol))
                .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
                .map(|local| local.r#type.clone())
                .filter(|ty| matches!(ty, Type::Object { .. }))
        } else {
            None
        };
        let mut ty = if matches!(
            node.expression().kind(),
            SyntaxKind::ThisKeyword | SyntaxKind::SuperKeyword
        ) {
            self.instance_this.as_ref().map(|l| l.r#type.clone())
        } else if node.expression().kind() == SyntaxKind::CallExpression {
            self.planned_class_method_call_result(node.expression())
                .or_else(|| self.ty(node.expression()).ok())
        } else {
            stored.or_else(|| self.ty(node.expression()).ok())
        };
        // A bound identifier lowers to its binding's representation. A
        // concrete non-object binding cannot become a class handle, so do not
        // fork the whole lowering state merely to rediscover it.
        let concrete_binding = node.expression().kind() == SyntaxKind::Identifier && {
            let symbol = self.symbol(node.expression());
            self.bindings
                .get(&symbol)
                .or_else(|| self.module_bindings.get(&symbol))
                .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
                .is_some_and(|local| {
                    !matches!(
                        local.r#type,
                        Type::Object { .. } | Type::Dyn | Type::Union { .. }
                    )
                })
        };
        // Only an erased (`any`), unknown or union view can hide a represented
        // class handle; a concrete scalar/record/container view cannot.
        let hidden_class = matches!(&ty, None | Some(Type::Dyn | Type::Union { .. }));
        if hidden_class && !concrete_binding {
            let mut probe = self.diagnostic_fork();
            let represented = probe
                .expression(node.expression())
                .ok()
                .map(|value| value.ty());
            if matches!(represented, Some(Type::Object { .. })) {
                ty = represented;
            }
        }
        if !matches!(&ty, Some(Type::Object { .. })) {
            return Ok(None);
        }
        let checker_ty = ty.expect("class receiver probe checked above");
        // A namespace export such as mod.Client.prototype.send holds the
        // class constructor. Its prototype is not a constructed Client.
        // Read the live export once, then borrow the declared method through
        // the same receiver-aware slot used by instance property reads.
        let prototype = node.expression();
        if prototype.kind() == SyntaxKind::PropertyAccessExpression
            && prototype.name().text() == "prototype"
            && prototype.expression().kind() == SyntaxKind::PropertyAccessExpression
            && prototype.question_dot_token().is_nil()
            && node.question_dot_token().is_nil()
            && let Type::Object { class_name } = &checker_ty
            && let Some(index) = self.classes.definition_index_for_name(class_name)
            && parameter_abi::is_javascript(self.classes.definitions[index].node)
            && let Some((owner, method)) = self.classes.method(index, node.name().text())
        {
            let constructor = prototype.expression();
            let value = self.expression(constructor)?;
            let class = self.coerce(
                value,
                Type::Classval {
                    class_name: class_name.clone(),
                },
                constructor,
            )?;
            self.layout_class(index)?;
            self.request_dynamic_method(owner, node.name().text(), method)?;
            return Ok(Some(Expr::LibCall {
                r#fn: "class.prototypeGet".into(),
                args: vec![
                    class,
                    Expr::StrLit {
                        value: node.name().text().into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                ],
                r#type: Type::Dyn,
                loc: self.loc(node),
            }));
        }
        let mut obj = if node.expression().kind() == SyntaxKind::SuperKeyword {
            self.this_expression(node.expression())?
        } else if parameter_abi::is_javascript(node)
            && node.expression().kind() == SyntaxKind::PropertyAccessExpression
            && node.question_dot_token().is_nil()
            && node.expression().question_dot_token().is_nil()
            && node.expression().expression().kind() == SyntaxKind::ThisKeyword
        {
            self.condition_value(node.expression())?
        } else {
            self.expression(node.expression())?
        };
        // `fields.size` on a Map subclass reads the backing Map.
        if let Some(value) = self.byte_subclass_property(&obj, node)? {
            return Ok(Some(value));
        }
        if node.name().text() == "size" && self.map_subclass_member(&obj.ty(), "size") {
            let storage = self.map_subclass_storage(obj, node.expression())?;
            return self.map_intrinsic(node, storage, "size", vec![]).map(Some);
        }
        if matches!(obj.ty(), Type::Record { .. }) && self.namespace_capsule(&checker_ty) {
            return Ok(None);
        }
        if obj.ty() == Type::Dyn
            && parameter_abi::is_javascript(node)
            && matches!(
                node.expression().kind(),
                SyntaxKind::PropertyAccessExpression | SyntaxKind::NewExpression
            )
            && node.question_dot_token().is_nil()
            && matches!(&checker_ty, Type::Object { .. })
        {
            // An unchecked getter can return a different class from the
            // one inferred from its initial contents. Keep the live receiver
            // and evaluate it once before reading the nested data field.
            let key = Expr::StrLit {
                value: node.name().text().into(),
                r#type: Type::String,
                loc: self.loc(node),
            };
            return Ok(Some(self.dynamic_get(node, obj, key)));
        }
        if !matches!(obj.ty(), Type::Object { .. }) {
            // A caught binding or an owning union can reach this path through
            // a checker-narrowed class view. Apply that view at the receiver
            // boundary before demanding the nominal class handle.
            obj = self.narrowed(obj, node.expression())?;
            if let Some(value) = self.byte_subclass_property(&obj, node)? {
                return Ok(Some(value));
            }
        }
        if matches!(obj.ty(), Type::Union { .. } | Type::Dyn)
            && primitives::primitive_source(node.expression()).kind() == SyntaxKind::Identifier
        {
            // The checker's nominal view (for example a JSDoc `@param {Error}`)
            // is not the binding's owning representation: callers pass other
            // values too. Leave the read to the ordinary owning-value property
            // path; re-reading an identifier receiver has no effects.
            return Ok(None);
        }
        let Type::Object { class_name } = obj.ty() else {
            let reason = format!(
                "class receiver has no object representation (runtime {:?}, checker {:?})",
                obj.ty(),
                checker_ty
            );
            return Err(self.refuse(node, &reason));
        };
        let field = node.name().text().to_string();
        // A native EventEmitter method read as a value (`this.emit.bind(...)`)
        // on a subclass that does not declare it: the runtime returns a
        // callable bound to the instance's native emitter.
        if self.classes.subclass(&class_name, event_emitters::CLASS)
            && matches!(
                field.as_str(),
                "on" | "addListener"
                    | "once"
                    | "prependListener"
                    | "prependOnceListener"
                    | "off"
                    | "removeListener"
                    | "emit"
                    | "listenerCount"
            )
            && {
                let parent = node.parent();
                !(parent.kind() == SyntaxKind::CallExpression && parent.expression() == node)
            }
            && self
                .classes
                .definitions
                .iter()
                .position(|definition| definition.name == class_name)
                .is_some_and(|index| self.classes.method(index, &field).is_none())
        {
            let receiver = self.coerce(obj, Type::Dyn, node.expression())?;
            let key = Expr::StrLit {
                value: field,
                r#type: Type::String,
                loc: self.loc(node.name()),
            };
            return Ok(Some(self.dynamic_get(node, receiver, key)));
        }
        if node.kind() == SyntaxKind::PropertyAccessExpression
            && let Some(value) = self.stream_member(node, node, &class_name)?
        {
            return Ok(Some(value));
        }
        if self.classes.subclass(&class_name, dom_events::CLASS) {
            let result = match field.as_str() {
                "type" => Some(Type::String),
                "bubbles" | "cancelable" | "composed" | "defaultPrevented" | "isTrusted"
                | "cancelBubble" => Some(Type::Bool),
                "eventPhase" => Some(Type::F64),
                "target" | "currentTarget" | "srcElement" => Some(Type::Dyn),
                _ => None,
            };
            if let Some(result) = result {
                if class_name != dom_events::CLASS {
                    return Err(
                        self.refuse(node, "native Event subclass initialization is not ported")
                    );
                }
                let value = Expr::LibCall {
                    r#fn: "dom.eventGet".into(),
                    args: vec![
                        obj,
                        Expr::StrLit {
                            value: field,
                            r#type: Type::String,
                            loc: self.loc(node),
                        },
                    ],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                };
                return self.coerce(value, result, node).map(Some);
            }
        }
        if field == "constructor" && node.expression().kind() != SyntaxKind::SuperKeyword {
            if parameter_abi::is_javascript(node) || matches!(self.ty(node), Ok(Type::Dyn)) {
                let object = self.coerce(obj, Type::Dyn, node.expression())?;
                return Ok(Some(self.dynamic_get(
                    node,
                    object,
                    Expr::StrLit {
                        value: "constructor".into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                )));
            }
            return Ok(Some(Expr::LibCall {
                r#fn: "class.instanceConstructor".into(),
                args: vec![obj],
                r#type: Type::Classval {
                    class_name: class_name.clone(),
                },
                loc: self.loc(node),
            }));
        }
        if class_name == weak_maps::CLASS || class_name == weak_sets::CLASS {
            return Err(self.refuse(
                node,
                "weak collection property access and extracted methods are not ported",
            ));
        }
        if class_name == async_context::CLASS {
            return Err(self.refuse(
                node,
                "AsyncLocalStorage property reads and extracted methods are not ported",
            ));
        }
        if field == "cause" && self.classes.subclass(&class_name, "%Error") {
            // Error options install `cause` as an own data property only when
            // it is present. It lives in the Error object's dynamic own-key
            // store so `in`, `instanceof`, typeof and aliasing observe the
            // same payload instead of a synthesized fixed class slot.
            let value = self.coerce(obj, Type::Dyn, node.expression())?;
            return Ok(Some(self.dynamic_get(
                node,
                value,
                Expr::StrLit {
                    value: field,
                    r#type: Type::String,
                    loc: self.loc(node),
                },
            )));
        }
        let index = self
            .classes
            .definitions
            .iter()
            .position(|d| d.name == class_name)
            .ok_or_else(|| self.refuse(node, "class property has no source descriptor"))?;
        let lookup = if node.expression().kind() == SyntaxKind::SuperKeyword {
            self.classes.definitions[index].base.ok_or_else(|| {
                self.refuse(node, "super property requires a derived instance body")
            })?
        } else {
            index
        };
        if self.classes.accessor(lookup, &field).is_some() {
            let value = self.accessor_call(node, obj, &field, None)?.unwrap();
            if parameter_abi::is_javascript(node) && value.ty() == Type::Dyn {
                return Ok(Some(value));
            }
            return Ok(Some(self.narrowed(value, node)?));
        }
        if let Some(value) = self.abstract_property_get(node, obj.clone(), &field)? {
            return Ok(Some(self.narrowed(value, node)?));
        }
        if node.expression().kind() == SyntaxKind::SuperKeyword
            && self.function_based(index)
            && self.classes.method(lookup, &field).is_none()
        {
            return Ok(Some(self.function_super_member(
                index,
                node.expression(),
                &field,
            )?));
        }
        if node.expression().kind() == SyntaxKind::SuperKeyword {
            return Err(self.refuse(
                node,
                "super data-property reads require prototype descriptors",
            ));
        }
        // A typed method used as a condition also reads the live prototype.
        // Use the descriptor path so overrides and receiver effects survive.
        let parent = node.parent();
        let method_guard = match parent.kind() {
            SyntaxKind::ConditionalExpression => parent.condition() == node,
            SyntaxKind::IfStatement | SyntaxKind::WhileStatement => parent.expression() == node,
            SyntaxKind::PrefixUnaryExpression => parent.operator() == SyntaxKind::ExclamationToken,
            _ => false,
        };
        let js_class = parameter_abi::is_javascript(self.classes.definitions[index].node);
        if js_class && self.checker_any(node) && self.field_type(&class_name, &field).is_none() {
            // An instanceof guard only proves the base class. If a subclass
            // supplies the property through a getter, reserving a data slot
            // on the base would bypass that getter for every derived object.
            let mut getters = Vec::new();
            for child in 0..self.classes.definitions.len() {
                if child != index
                    && self.classes.subclass_at(child, &class_name)
                    && let Some((owner, getter, _)) = self.classes.accessor(child, &field)
                    && owner == child
                    && !getter.is_nil()
                {
                    getters.push((owner, getter));
                }
            }
            if !getters.is_empty() {
                for (owner, getter) in getters {
                    self.request_accessor(owner, &field, false, getter)?;
                }
                let value = self.coerce(obj, Type::Dyn, node.expression())?;
                return Ok(Some(self.dynamic_get(
                    node,
                    value,
                    Expr::StrLit {
                        value: field,
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                )));
            }
        }
        // A JavaScript factory can return a subclass through a base-class
        // signature. A method introduced only on the subclass must remain
        // reachable before checker-any reads allocate new data fields.
        let has_method = self.classes.method(lookup, &field).is_some();
        let derived_method = js_class
            && !has_method
            && parent.kind() == SyntaxKind::CallExpression
            && parent.expression() == node
            && self.field_type(&class_name, &field).is_none()
            && self
                .classes
                .definitions
                .iter()
                .enumerate()
                .any(|(child, _)| {
                    child != index
                        && self.classes.subclass_at(child, &class_name)
                        && self.classes.method(child, &field).is_some()
                });
        if derived_method || ((js_class || method_guard) && has_method) {
            self.layout_class(index)?;
            let methods = self.classes.dynamic_method_candidates_for_type(
                &Type::Object {
                    class_name: class_name.clone(),
                },
                &field,
                &self.unions,
            );
            for method in methods {
                let owner = self
                    .classes
                    .definition_index_for_node(method.parent())
                    .ok_or_else(|| self.refuse(node, "prototype method has no owner"))?;
                // Erased dispatch gathers every same-named method; a
                // candidate without an erased form (an async generator such
                // as Recker's `HlsPromise.stream` reached by undici's
                // `body.stream()`) stays out of the dynamic table instead of
                // failing the program.
                if let Err(error) = self.request_dynamic_method(owner, &field, method)
                    && !error.contains("erased generator, super, private, capturing or dynamically created prototype methods are not ported")
                {
                    return Err(error);
                }
            }
            let receiver = self.coerce(obj, Type::Dyn, node.expression())?;
            return Ok(Some(self.dynamic_get(
                node,
                receiver,
                Expr::StrLit {
                    value: field,
                    r#type: Type::String,
                    loc: self.loc(node),
                },
            )));
        }
        // Builtin Error layouts are a fixed header; members they do not own
        // (`new Error().stack`, decorations) live in the Error object's
        // dynamic property store, where class_set already writes them.
        if (ir::builtin_error_class(&class_name)
            || (field == "stack" && self.classes.subclass(&class_name, "%Error")))
            && self.field_type(&class_name, &field).is_none()
        {
            let loc = self.loc(node);
            let value = self.coerce(obj, Type::Dyn, node.expression())?;
            let read = if field == "stack" {
                // The same property read, which also asks for the source
                // frames of every construction site to be kept.
                Expr::LibCall {
                    r#fn: "error.stack".into(),
                    args: vec![value],
                    r#type: Type::Dyn,
                    loc,
                }
            } else {
                self.dynamic_get(
                    node,
                    value,
                    Expr::StrLit {
                        value: field.clone(),
                        r#type: Type::String,
                        loc,
                    },
                )
            };
            return Ok(Some(self.narrowed(read, node)?));
        }
        let mut ty = self.ensure_contract_field(&class_name, &field, node)?;
        if ty.is_none()
            && parameter_abi::is_javascript(self.classes.definitions[index].node)
            && self.checker_any(node)
            && !self
                .classes
                .prototype_fields
                .contains_key(&(index, field.clone()))
        {
            // Checked JavaScript commonly hydrates instances through a key
            // loop or a helper-owned alias and later reads a concrete property
            // by name. The read establishes the closed native slot; the
            // dynamic write dispatcher then stores that key without adding an
            // open property bag. Restrict this fallback to checker-any data:
            // typed prototype methods and accessors keep their descriptor path.
            ty = Some(self.ensure_dynamic_class_field(&class_name, &field, node)?);
        }
        if ty.is_none()
            && self
                .classes
                .prototype_fields
                .contains_key(&(index, field.clone()))
        {
            let value = self.coerce(obj, Type::Dyn, node.expression())?;
            return Ok(Some(self.narrowed(
                self.dynamic_get(
                    node,
                    value,
                    Expr::StrLit {
                        value: field,
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                ),
                node,
            )?));
        }
        // JS constructors can add fields indirectly through an alias of
        // this. Read missing layout slots from the live property store.
        if ty.is_none() && parameter_abi::is_javascript(node) {
            let value = self.coerce(obj, Type::Dyn, node.expression())?;
            return Ok(Some(self.dynamic_get(
                node,
                value,
                Expr::StrLit {
                    value: field,
                    r#type: Type::String,
                    loc: self.loc(node),
                },
            )));
        }
        if ty.is_none()
            && (self.classes.subclass(&class_name, "%Error")
                || self.classes.native_heritage(&class_name))
        {
            // Object.assign and ordinary writes may decorate an Error while
            // retaining its nominal identity. Extra own fields live in the
            // Error object's shared dynamic property store.
            let value = self.coerce(obj, Type::Dyn, node.expression())?;
            return Ok(Some(self.narrowed(
                self.dynamic_get(
                    node,
                    value,
                    Expr::StrLit {
                        value: field,
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                ),
                node,
            )?));
        }
        let ty = ty.ok_or_else(|| {
            let owner = self
                .classes
                .definitions
                .iter()
                .find(|definition| definition.name == class_name)
                .map(|definition| {
                    format!(
                        "{} in {}",
                        definition
                            .token
                            .as_ref()
                            .map_or("anonymous", |token| token.name.as_str()),
                        definition.file
                    )
                })
                .unwrap_or_else(|| "unknown class".into());
            self.refuse(
                node,
                &format!("class property {class_name}.{field} is not ported ({owner})"),
            )
        })?;
        let value = Expr::FieldGet {
            obj: Box::new(obj),
            class_name: class_name.clone(),
            field: field.clone(),
            r#type: ty,
            loc: self.loc(node),
        };
        if value.ty() == Type::Dyn {
            // Dyn is the owning representation of an own JavaScript slot.
            // Keep that representation at extraction time; a typed consumer
            // can request a checked view through `expected_expression`, while
            // a call must see the actual stored function contract rather than
            // the checker's declaration-only return type.
            return Ok(Some(value));
        }
        if let Type::Union { union_id } = value.ty()
            && self.unions[union_id].arms.contains(&Type::Dyn)
        {
            let parent = node.parent();
            if parent.kind() == SyntaxKind::CallExpression && parent.expression() == node {
                // An own field introduced by checked JavaScript is stored as
                // a live dynamic value. Call that value directly instead of
                // first projecting it through the checker's nominal method
                // return type. Borrowed prototype methods can legitimately
                // return the borrowing receiver rather than their declaring
                // class, and the dynamic call boundary preserves that JS
                // identity without a spurious nominal result check.
                return self.coerce(value, Type::Dyn, node).map(Some);
            }
        }
        if let Type::Union { union_id } = value.ty()
            && self.unions[union_id]
                .arms
                .iter()
                .any(|arm| matches!(arm, Type::Func { .. }))
        {
            let parent = node.parent();
            // `this.callback!(...)` / `(this.callback)(...)` still call the
            // field: look through the non-null assertion and parentheses.
            let mut callee = node;
            while matches!(
                callee.parent().kind(),
                SyntaxKind::NonNullExpression | SyntaxKind::ParenthesizedExpression
            ) {
                callee = callee.parent();
            }
            if callee.parent().kind() == SyntaxKind::CallExpression
                && callee.parent().expression() == callee
            {
                // Keep the live slot through the call. A definite-assignment
                // assertion does not prevent the field containing undefined.
                return self.coerce(value, Type::Dyn, node).map(Some);
            }
            if matches!(
                parent.kind(),
                SyntaxKind::BinaryExpression
                    | SyntaxKind::IfStatement
                    | SyntaxKind::TypeOfExpression
                    | SyntaxKind::WhileStatement
                    | SyntaxKind::DoStatement
            ) {
                return Ok(Some(value));
            }
            // `this.socketFactory ? this.socketFactory() : new Socket()`
            // (Recker's FTP client) and `!this.handler`: a truth test reads
            // the owning tagged slot.
            if (parent.kind() == SyntaxKind::ConditionalExpression && parent.condition() == node)
                || (parent.kind() == SyntaxKind::PrefixUnaryExpression
                    && parent.operator() == SyntaxKind::ExclamationToken)
            {
                return Ok(Some(value));
            }
            if parent.kind() == SyntaxKind::VariableDeclaration && parent.initializer() == node {
                // Retain the owning tagged slot in a local. A later direct
                // call narrows/checks the callable arm without erasing either
                // the function identity or its possible undefined value.
                return Ok(Some(value));
            }
            if parent.kind() == SyntaxKind::PropertyAssignment
                && parent.initializer() == node
                && parent.parent().kind() == SyntaxKind::ObjectLiteralExpression
            {
                // Copy the current slot into the new object, including its
                // undefined tag. The destination field checks the callable ABI.
                return Ok(Some(value));
            }
            if matches!(
                parent.kind(),
                SyntaxKind::CallExpression | SyntaxKind::NewExpression
            ) && parent.expression() != node
                && parent
                    .arguments()
                    .into_iter()
                    .any(|argument| argument == node)
            {
                // `chain.unshift(this.middleware)`: an argument is converted
                // by the callee's parameter contract exactly like the owning
                // slot retained by a local initializer above.
                return Ok(Some(value));
            }
            if matches!(
                parent.kind(),
                SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression
            ) {
                return Ok(Some(value));
            }
            if parent.kind() == SyntaxKind::PropertyAccessExpression
                && parent.expression() == node
                && matches!(parent.name().text(), "bind" | "call" | "apply")
            {
                // `this.emit.bind(this, 'connection')`: the dynamic function
                // value owns bind/call/apply (an absent slot throws there).
                return self.coerce(value, Type::Dyn, node).map(Some);
            }
            return Err(self.refuse(
                node,
                "reading a nullable function field as a value needs an owning callable contract",
            ));
        }
        if self.checker_any(node)
            && let Some(class) = self
                .classes
                .definitions
                .iter()
                .find(|class| class.name == class_name)
            && let Some(target) = self
                .class_contract(class.node)
                .and_then(|hint| hint.fields.iter().find(|(name, _)| *name == field))
                .and_then(|(_, ty)| ty.clone())
        {
            if value.ty() == target {
                return Ok(Some(value));
            }
            // A public JS declaration supplies a contract, not checker-local
            // inference for the implementation. Verify extraction from storage.
            let value = self.coerce(value, Type::Dyn, node)?;
            return Ok(Some(self.coerce(value, target, node)?));
        }
        Ok(Some(self.narrowed(value, node)?))
    }

    pub(in crate::frontend) fn class_set(&mut self, node: Node) -> Result<Option<Stmt>, String> {
        if node.left().name().kind() == SyntaxKind::PrivateIdentifier {
            let expr = self.private_assignment(node)?;
            return Ok(Some(Stmt::Expression {
                expr,
                loc: self.loc(node),
            }));
        }
        if let Some(expr) = self.class_accessor_assignment(node)? {
            return Ok(Some(Stmt::Expression {
                expr,
                loc: self.loc(node),
            }));
        }
        let member = node.left();
        let mut ty = if member.expression().kind() == SyntaxKind::ThisKeyword {
            self.instance_this.as_ref().map(|l| l.r#type.clone())
        } else {
            self.ty(member.expression()).ok()
        };
        if matches!(&ty, None | Some(Type::Dyn | Type::Union { .. })) {
            let mut probe = self.diagnostic_fork();
            let represented = probe
                .expression(member.expression())
                .ok()
                .map(|value| value.ty());
            if matches!(represented, Some(Type::Object { .. })) {
                ty = represented;
            }
        }
        if !matches!(ty, Some(Type::Object { .. })) {
            return Ok(None);
        }
        if member.expression().kind() != SyntaxKind::ThisKeyword {
            // The checker can narrow a receiver the native lowering keeps
            // erased (`session.constructor !== Session` in ssh2's server):
            // such a write is an ordinary dynamic property assignment.
            let mut probe = self.diagnostic_fork();
            if probe
                .expression(member.expression())
                .is_ok_and(|value| matches!(value.ty(), Type::Dyn | Type::Caught))
            {
                return Ok(None);
            }
        }
        let obj = self.expression(member.expression())?;
        let Type::Object { class_name } = obj.ty() else {
            return Err(self.refuse(node, "class write needs an object"));
        };
        if ir::builtin_error_class(&class_name) {
            let obj = self.coerce(obj, Type::Dyn, member.expression())?;
            let key = Expr::StrLit {
                value: member.name().text().into(),
                r#type: Type::String,
                loc: self.loc(member),
            };
            return Ok(Some(self.dynamic_property_set(node, obj, key)?));
        }
        let field = member.name().text().to_string();
        if class_name == weak_maps::CLASS || class_name == weak_sets::CLASS {
            return Err(self.refuse(
                node,
                "weak collection property access and extracted methods are not ported",
            ));
        }
        if class_name == async_context::CLASS {
            return Err(self.refuse(node, "AsyncLocalStorage property writes are not ported"));
        }
        // The stream reads what replaces its methods as ordinary properties.
        if self.classes.stream_slot(&class_name, &field)
            && self.field_type(&class_name, &field).is_none()
        {
            let obj = self.coerce(obj, Type::Dyn, member.expression())?;
            let key = Expr::StrLit {
                value: field,
                r#type: Type::String,
                loc: self.loc(member),
            };
            return Ok(Some(self.dynamic_property_set(node, obj, key)?));
        }
        let ty = if let Some(ty) = self.ensure_contract_field(&class_name, &field, node)? {
            ty
        } else {
            // JavaScript can introduce an own slot from a method after the
            // constructor has run. Preserve it as owned dynamic data rather
            // than confusing it with a prototype method.
            self.ensure_dynamic_class_field(&class_name, &field, node)?
        };
        let value = self.expected_expression(node.right(), ty)?;
        Ok(Some(Stmt::FieldSet {
            obj,
            class_name,
            field,
            value,
            loc: self.loc(node),
        }))
    }

    pub(in crate::frontend) fn class_index_slot(
        &mut self,
        class_name: &str,
        field: &str,
        site: Node,
    ) -> Result<Type, String> {
        if field == "__proto__" {
            return Err(self.refuse(site, "ordinary prototype writes are not ported"));
        }
        let index = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == class_name)
            .ok_or_else(|| self.refuse(site, "indexed class property has no source descriptor"))?;
        self.layout_class(index)?;
        if self.classes.accessor(index, field).is_some()
            || self.classes.method(index, field).is_some()
        {
            return Err(self.refuse(
                site,
                "indexed class accessors and prototype methods need their native descriptors",
            ));
        }
        if let Some(ty) = self.ensure_contract_field(class_name, field, site)? {
            Ok(ty)
        } else {
            self.ensure_dynamic_class_field(class_name, field, site)
        }
    }

    /// `value instanceof Promise` against the standard constructor. Native
    /// promises share one owning representation, so a typed Promise operand
    /// is always an instance and an erased operand checks the live brand.
    /// Every other represented value is a primitive, record, array or native
    /// handle whose prototype chain cannot reach Promise.prototype. The left
    /// operand is evaluated exactly once.
    fn promise_instanceof(&mut self, node: Node) -> Result<Expr, String> {
        let value = self.expression(node.left())?;
        let loc = self.loc(node);
        let constant = |value: Expr, result: bool| Expr::Sequence {
            stmts: vec![Stmt::Expression {
                expr: value,
                loc: loc.clone(),
            }],
            result: Box::new(Expr::BoolLit {
                value: result,
                r#type: Type::Bool,
                loc: loc.clone(),
            }),
            r#type: Type::Bool,
            loc: loc.clone(),
        };
        match value.ty() {
            Type::Promise { .. } => Ok(constant(value, true)),
            Type::F64 | Type::String | Type::Bool | Type::Null | Type::Undefined | Type::Void => {
                Ok(constant(value, false))
            }
            _ => {
                let dynamic = self.coerce(value, Type::Dyn, node.left())?;
                Ok(Expr::DynTest {
                    value: Box::new(dynamic),
                    test: "promise".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc,
                })
            }
        }
    }

    pub(in crate::frontend) fn class_instanceof(&mut self, node: Node) -> Result<Expr, String> {
        if node.right().kind() == SyntaxKind::Identifier && node.right().text() == "Promise" {
            let symbol = self.symbol(node.right());
            if symbol != 0 && self.standard_promise(SymbolId(symbol)) {
                return self.promise_instanceof(node);
            }
        }
        let value = if node.left().kind() == SyntaxKind::Identifier
            && let Ok(local) = self.binding(node.left())
            && local.r#type == Type::Caught
        {
            Expr::VarRef {
                local_id: local.id,
                r#type: Type::Caught,
                loc: self.loc(node.left()),
            }
        } else {
            self.expression(node.left())?
        };
        if self.standard_bigint_value(node.right()) {
            // Boxed BigInt objects are outside the represented native domain;
            // every supported primitive/owned value therefore fails this brand
            // test, while the left operand is still evaluated exactly once.
            return Ok(Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: value,
                    loc: self.loc(node.left()),
                }],
                result: Box::new(Expr::BoolLit {
                    value: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                }),
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        if node.right().kind() == SyntaxKind::Identifier && node.right().text() == "RegExp" && {
            let symbol = self.symbol(node.right());
            self.regex_symbol(symbol)
        } {
            return Ok(match value.ty() {
                Type::Regex => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: true,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                Type::Dyn | Type::Caught => Expr::DynTest {
                    value: Box::new(self.coerce(value, Type::Dyn, node.left())?),
                    test: "regex".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                _ => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        if node.right().kind() == SyntaxKind::Identifier && node.right().text() == "Array" && {
            let symbol = self.symbol(node.right());
            self.primitive_symbol(symbol, "Array", None)
        } {
            // `x instanceof Array` against the global Array constructor.
            let known = match value.ty() {
                Type::Array { .. } => Some(true),
                Type::Dyn | Type::Caught => None,
                _ => Some(false),
            };
            return Ok(match known {
                None => Expr::DynTest {
                    value: Box::new(self.coerce(value, Type::Dyn, node.left())?),
                    test: "arrayInstance".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                Some(result) => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: result,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        let right_name = node.right().text();
        let typed_array = match right_name {
            "Uint8Array" => Some(("u8", "bytes.u8")),
            "Float32Array" => Some(("f32", "bytes.f32")),
            "Float64Array" => Some(("f64", "bytes.f64")),
            _ => None,
        };
        if node.right().kind() == SyntaxKind::Identifier
            && let Some((element, test)) = typed_array
            && {
                let symbol = self.symbol(node.right());
                self.primitive_symbol(symbol, right_name, None)
            }
        {
            return Ok(match value.ty() {
                ty if matches!(&ty, Type::Bytes { elem } if elem == element)
                    || matches!(&ty, Type::Object { class_name } if element == "u8"
                        && self.classes.subclass(class_name, map_bases::UINT8)) =>
                {
                    Expr::Sequence {
                        stmts: vec![Stmt::Expression {
                            expr: value,
                            loc: self.loc(node.left()),
                        }],
                        result: Box::new(Expr::BoolLit {
                            value: true,
                            r#type: Type::Bool,
                            loc: self.loc(node),
                        }),
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }
                }
                Type::Dyn => Expr::DynTest {
                    value: Box::new(value),
                    test: test.into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                _ => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        // `self instanceof DataView` (Effect's Hash): DataViews have one
        // reserved record layout; erased values test that brand.
        if node.right().kind() == SyntaxKind::Identifier && node.right().text() == "DataView" && {
            let symbol = self.symbol(node.right());
            self.primitive_symbol(symbol, "DataView", None)
        } {
            let ty = value.ty();
            return Ok(if matches!(ty, Type::Dyn | Type::Caught) {
                let value = if ty == Type::Caught {
                    self.coerce(value, Type::Dyn, node.left())?
                } else {
                    value
                };
                Expr::DynTest {
                    value: Box::new(value),
                    test: "dataView".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                }
            } else {
                Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: self.is_data_view(&ty),
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                }
            });
        }
        if node.right().kind() == SyntaxKind::Identifier
            && node.right().text() == "ArrayBuffer"
            && {
                let symbol = self.symbol(node.right());
                self.primitive_symbol(symbol, "ArrayBuffer", None)
            }
        {
            return Ok(match value.ty() {
                Type::Dyn | Type::Caught => Expr::DynTest {
                    value: Box::new(value),
                    test: "arrayBuffer".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                _ => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        if node.right().kind() == SyntaxKind::Identifier && node.right().text() == "URL" && {
            let symbol = self.symbol(node.right());
            (!self.bindings.contains_key(&symbol)
                && !self.module_bindings.contains_key(&symbol)
                && !self.outer.iter().any(|scope| scope.contains_key(&symbol)))
                || self.primitive_symbol(symbol, "URL", None)
        } {
            let value = if value.ty() == Type::Dyn {
                value
            } else {
                self.coerce(value, Type::Dyn, node.left())?
            };
            return Ok(Expr::DynTest {
                value: Box::new(value),
                test: "url".into(),
                negated: false,
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        if self.standard_buffer_value(node.right()) {
            let value = self.coerce(value, Type::Dyn, node.left())?;
            return Ok(Expr::LibCall {
                r#fn: "buffer.isBuffer".into(),
                args: vec![value],
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        let date_symbol = self.symbol(node.right());
        if node.right().kind() == SyntaxKind::Identifier
            && node.right().text() == "Date"
            && self.primitive_symbol(date_symbol, "Date", None)
        {
            return Ok(match value.ty() {
                Type::Dyn => Expr::DynTest {
                    value: Box::new(value),
                    test: "date".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                _ => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        if node.right().kind() == SyntaxKind::Identifier
            && matches!(node.right().text(), "Map" | "Set")
            && {
                let symbol = self.symbol(node.right());
                self.primitive_symbol(symbol, node.right().text(), None)
            }
        {
            let brand = node.right().text().to_ascii_lowercase();
            return Ok(match (&value.ty(), brand.as_str()) {
                (Type::Map { .. }, "map") | (Type::Set { .. }, "set") => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: true,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                // `accumulator instanceof Map` for `class X extends Map`.
                (ty @ Type::Object { .. }, "map") if self.map_subclass_instance(ty) => {
                    Expr::Sequence {
                        stmts: vec![Stmt::Expression {
                            expr: value,
                            loc: self.loc(node.left()),
                        }],
                        result: Box::new(Expr::BoolLit {
                            value: true,
                            r#type: Type::Bool,
                            loc: self.loc(node),
                        }),
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }
                }
                (Type::Dyn, _) => Expr::DynTest {
                    value: Box::new(value),
                    test: brand,
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                _ => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        if self.standard_object(node.right()) {
            return Ok(match value.ty() {
                Type::Object { .. }
                | Type::Record { .. }
                | Type::Array { .. }
                | Type::Map { .. }
                | Type::Set { .. }
                | Type::Func { .. }
                | Type::Classval { .. }
                | Type::Promise { .. }
                | Type::Bytes { .. }
                | Type::Child
                | Type::Stats => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: true,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                Type::F64
                | Type::Bigint
                | Type::String
                | Type::Bool
                | Type::Symbol
                | Type::Null
                | Type::Undefined
                | Type::Void => Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: self.loc(node.left()),
                    }],
                    result: Box::new(Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                _ => Expr::DynTest {
                    value: Box::new(self.coerce(value, Type::Dyn, node.left())?),
                    test: "objectInstance".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
            });
        }
        let index = self.class_symbol(node.right());
        let mut current = index;
        let mut override_hook = false;
        while let Some(owner) = current {
            let definition = &self.classes.definitions[owner];
            let class = definition.node;
            current = definition.base;
            if !class.is_nil()
                && class.members().into_iter().any(|method| {
                    method.kind() == SyntaxKind::MethodDeclaration
                        && method.modifier_flags().intersects(ModifierFlags::STATIC)
                        && method.name().kind() == SyntaxKind::ComputedPropertyName
                        && self.member_symbol_key(method.name())
                            == Some(ir::SymbolMethodKey::HasInstance)
                })
            {
                override_hook = true;
                break;
            }
        }
        let Some(index) = index.filter(|_| !override_hook) else {
            let constructor = self.expression(node.right())?;
            let value = self.coerce(value, Type::Dyn, node.left())?;
            let constructor = self.coerce(constructor, Type::Dyn, node.right())?;
            return Ok(Expr::LibCall {
                r#fn: "dyn.valueInstanceof".into(),
                args: vec![value, constructor],
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        };
        self.layout_class(index)?;
        let class_name = self.classes.definitions[index].name.clone();
        let direct = matches!(value.ty(), Type::Object { class_name: left } if self.classes.hierarchy(&left) && self.classes.hierarchy(&class_name));
        // WeakSet already has an instance handle. Testing its brand must not
        // invoke the unsupported adapter for erasing its private properties.
        let value = if value.ty() == Type::Caught || direct || weak_sets::instance(&value.ty()) {
            value
        } else {
            self.coerce(value, Type::Dyn, node.left())?
        };
        let intrinsic = if self.classes.subclass(&class_name, "%Error") {
            "dyn.errInstanceof"
        } else {
            "dyn.classInstanceof"
        };
        let test = |value: Expr, loc: Loc| {
            if value.ty() == Type::Caught {
                Expr::CaughtTest {
                    value: Box::new(value),
                    test: "instanceof".into(),
                    class_name: class_name.clone(),
                    r#type: Type::Bool,
                    loc,
                }
            } else if value.ty() == Type::Dyn {
                Expr::LibCall {
                    r#fn: intrinsic.into(),
                    args: vec![
                        value,
                        Expr::StrLit {
                            value: class_name.clone(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        },
                    ],
                    r#type: Type::Bool,
                    loc,
                }
            } else {
                Expr::InstanceOf {
                    value: Box::new(value),
                    class_name: class_name.clone(),
                    r#type: Type::Bool,
                    loc,
                }
            }
        };
        if !self.classes.definitions[index].node.is_nil() {
            let constructor = self.expression(node.right())?;
            if !matches!(constructor.ty(), Type::Classval { .. })
                || self.classes.definitions[index].node.kind() == SyntaxKind::ClassExpression
            {
                // Each evaluation of a class expression creates a fresh
                // constructor. Test its identity, independent of the layout
                // shared by every call of the factory. Erased exports also
                // need the live value for JavaScript's non-callable TypeError.
                let value = self.coerce(value, Type::Dyn, node.left())?;
                let constructor = self.coerce(constructor, Type::Dyn, node.right())?;
                return Ok(Expr::LibCall {
                    r#fn: "dyn.valueInstanceof".into(),
                    args: vec![value, constructor],
                    r#type: Type::Bool,
                    loc: self.loc(node),
                });
            }
            let value = if value.ty() == Type::Caught {
                test(value, self.loc(node))
            } else {
                value
            };
            let mut helper = helpers::Helper::new(
                &format!("instanceof_{class_name}"),
                vec![value.ty(), constructor.ty()],
                Type::Bool,
                self.loc(node),
            );
            helper.function.body.push(Stmt::Return {
                value: Some(if value.ty() == Type::Bool {
                    helper.read(&helper.param(0))
                } else {
                    test(helper.read(&helper.param(0)), helper.loc())
                }),
                loc: helper.loc(),
            });
            let callee = self.install_helper(helper.function);
            Ok(Expr::Call {
                callee,
                args: vec![value, constructor],
                r#type: Type::Bool,
                loc: self.loc(node),
            })
        } else {
            Ok(test(value, self.loc(node)))
        }
    }

    pub(in crate::frontend) fn error_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let member = node.expression();
        if member.kind() == SyntaxKind::Identifier
            && let Some(index) = self.class_symbol(member)
            && self.classes.definitions[index].node.is_nil()
            && ir::builtin_error_class(&self.classes.definitions[index].name)
        {
            // The standard Error family is callable as well as constructible;
            // both forms allocate the same fresh error instance.
            let (message, options) = self.error_message(node)?;
            return Ok(Some(Expr::LibCall {
                r#fn: "error.new".into(),
                args: std::iter::once(message).chain(options).collect(),
                r#type: self.classes.object(index),
                loc: self.loc(node),
            }));
        }
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || member.name().text() != "toString"
        {
            return Ok(None);
        }
        if !matches!(self.ty(member.expression()), Ok(Type::Object { .. })) {
            return Ok(None);
        }
        if !node.arguments().is_empty() {
            return Err(self.refuse(node, "Error.toString takes no arguments"));
        }
        let overrides = self
            .classes
            .definitions
            .iter()
            .enumerate()
            .filter(|(_, definition)| self.classes.subclass(&definition.name, "%Error"))
            .filter_map(|(index, _)| self.classes.method(index, "toString"))
            .collect::<Vec<_>>();
        for (owner, method) in overrides {
            let signature = self.request_method(owner, "toString", method)?;
            if signature.params.len() != 1 {
                return Err(self.refuse(
                    method,
                    "Error.toString override needs zero source parameters and no class captures",
                ));
            }
        }
        let value = self.expression(member.expression())?;
        let value = self.coerce(
            value,
            Type::Object {
                class_name: "%Error".into(),
            },
            node,
        )?;
        Ok(Some(Expr::LibCall {
            r#fn: "error.toString".into(),
            args: vec![value],
            r#type: Type::String,
            loc: self.loc(node),
        }))
    }
}

/// Keys a class object answers as a function (`name`, `length`, ...). Prototype
/// data with these keys lives in the separate prototype store.
fn prototype_intrinsic_key(key: &str) -> bool {
    matches!(
        key,
        "name" | "length" | "caller" | "arguments" | "toString" | "valueOf" | "hasOwnProperty"
    )
}

impl Lowerer<'_> {
    /// The heritage of `class extends klass {}` when `klass` is a function
    /// parameter (a class mixin).
    pub(in crate::frontend) fn parameter_heritage(&mut self, node: Node) -> Option<Node> {
        let heritage = node
            .heritage_clauses()
            .nodes()
            .into_iter()
            .find(|clause| clause.token() == SyntaxKind::ExtendsKeyword)
            .and_then(|clause| clause.types().nodes().into_iter().next())
            .map(|ty| ty.expression())?;
        if heritage.kind() != SyntaxKind::Identifier {
            return None;
        }
        let symbol = self.symbol(heritage);
        if symbol == 0 {
            return None;
        }
        let declaration = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .value_declaration;
        (!declaration.is_nil() && declaration.kind() == SyntaxKind::Parameter).then_some(heritage)
    }
}

/// The run-time argument list is the last parameter of a list constructor and
/// of the constructor of one class.
fn argument_list(helper: &helpers::Helper) -> Local {
    helper.param(helper.function.params.len() - 1)
}
