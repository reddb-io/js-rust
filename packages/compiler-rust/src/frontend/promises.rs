//! Standard Promise identities and synchronous factories; reactions stay queued.
use super::*;
use source_frontend::prelude::{SignatureKind, SymbolId, get_source_file_of_node};

fn dynamic_module_may_export_then(call: Node, specifier: Node) -> bool {
    let target = modules::resolved_dynamic_target(get_source_file_of_node(call), specifier);
    !target.is_nil()
        && target.statements().into_iter().any(|statement| {
            statement.kind() == SyntaxKind::FunctionDeclaration
                && !statement.name().is_nil()
                && statement.name().text() == "then"
        })
}

impl Lowerer<'_> {
    /// Resolve an already initialized, immutable local builtin specifier.
    /// Restrict this to an earlier statement in the same block so replacing
    /// the read with its literal cannot bypass the temporal dead zone.
    pub(super) fn static_builtin_import_specifier(&mut self, node: Node) -> Option<Node> {
        if matches!(
            node.kind(),
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
        ) {
            return Some(node);
        }
        if node.kind() != SyntaxKind::Identifier {
            return None;
        }
        let symbol = self.symbol(node);
        if symbol == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if declaration.is_nil()
            || declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.name().kind() != SyntaxKind::Identifier
            || !declaration.parent().flags().intersects(NodeFlags::CONST)
        {
            return None;
        }
        let literal = declaration.initializer();
        if !matches!(
            literal.kind(),
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
        ) || builtins::module(literal.text()).is_none()
        {
            return None;
        }
        let statement = declaration.parent().parent();
        let block = statement.parent();
        if statement.kind() != SyntaxKind::VariableStatement || block.kind() != SyntaxKind::Block {
            return None;
        }
        let mut current = node;
        while current.parent() != block {
            current = current.parent();
            if current.is_nil()
                || matches!(
                    current.kind(),
                    SyntaxKind::FunctionDeclaration
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::MethodDeclaration
                        | SyntaxKind::Constructor
                )
            {
                return None;
            }
        }
        let statements = block.statements().into_iter().collect::<Vec<_>>();
        let declaration_index = statements
            .iter()
            .position(|candidate| *candidate == statement)?;
        let use_index = statements
            .iter()
            .position(|candidate| *candidate == current)?;
        (declaration_index < use_index).then_some(literal)
    }

    pub(super) fn validate_constant_builtin_namespace(
        &mut self,
        declaration: Node,
        name: Node,
        module: &str,
    ) -> Result<(), String> {
        let symbol = self.symbol(name);
        let scope = declaration.parent().parent().parent();
        if symbol == 0 || scope.kind() != SyntaxKind::Block {
            return Err(self.refuse(name, "builtin import namespace scope is not represented"));
        }
        let mut pending = vec![scope];
        while let Some(node) = pending.pop() {
            if node.kind() == SyntaxKind::Identifier && node != name && self.symbol(node) == symbol
            {
                let member = node.parent();
                if member.kind() != SyntaxKind::PropertyAccessExpression
                    || member.expression() != node
                    || !member.question_dot_token().is_nil()
                {
                    return Err(self.refuse(
                        node,
                        "builtin import namespace value needs an owning descriptor",
                    ));
                }
                let member_name = member.name().text();
                if builtins::source(module, member_name).is_none()
                    && builtins::property(module, member_name).is_none()
                    && !(module == "util" && member_name == "promisify")
                {
                    // Recker's websocket `pipe` fallback reads
                    // `streamModule.Readable` and calls
                    // `pipelineModule.pipeline(...)` from runtime-named
                    // modules: reaching an unported member throws JSR1031
                    // where it is evaluated.
                    self.unported_namespace_members
                        .insert(member, format!("{module}.{member_name}"));
                    continue;
                }
                let consumer = member.parent();
                if consumer.kind() != SyntaxKind::CallExpression
                    || consumer.expression() != member
                    || !consumer.question_dot_token().is_nil()
                {
                    return Err(self.refuse(
                        member,
                        "builtin import member values need an owning descriptor",
                    ));
                }
            }
            node.for_each_child(&mut |child| {
                pending.push(child);
                false
            });
        }
        Ok(())
    }

    fn runtime_file_url_import(&mut self, node: Node) -> bool {
        let mut node = receivers::reference_node(node);
        // A query or fragment may change module identity but cannot change
        // the local file being looked up. Keep the full template at the call
        // site so each substitution still runs once, in source order.
        if node.kind() == SyntaxKind::TemplateExpression && node.head().text().is_empty() {
            let Some(first) = node.template_spans().nodes().into_iter().next() else {
                return false;
            };
            if !first.literal().text().starts_with(['?', '#']) {
                return false;
            }
            node = receivers::reference_node(first.expression());
        }
        // A local alias of pathToFileURL(path).href carries the same URL.
        // Inspect its origin, but evaluate the identifier at the import
        // site so the path expression runs exactly once.
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if symbol == 0 {
                return false;
            }
            let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
            if declaration.is_nil()
                || declaration.kind() != SyntaxKind::VariableDeclaration
                || declaration.initializer().is_nil()
                || !declaration.parent().flags().intersects(NodeFlags::CONST)
            {
                return false;
            }
            node = receivers::reference_node(declaration.initializer());
        }
        if node.kind() != SyntaxKind::PropertyAccessExpression || node.name().text() != "href" {
            return false;
        }
        let call = receivers::reference_node(node.expression());
        if call.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let callee = receivers::reference_node(call.expression());
        if callee.kind() != SyntaxKind::Identifier {
            return false;
        }
        let symbol = self.native_symbol(callee);
        self.native_functions
            .get(&symbol)
            .is_some_and(|(module, member)| *module == "url" && member == "pathToFileURL")
    }

    pub(super) fn standard_promise_all_call(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression || member.name().text() != "all" {
            return false;
        }
        let receiver = member.expression();
        let symbol = self.symbol(receiver);
        symbol != 0
            && self.checker.sym(SymbolId(symbol)).name.as_ref() == "Promise"
            && self.standard_promise(SymbolId(symbol))
    }

    fn dynamic_import_promise(
        &self,
        call: Node,
        specifier: Node,
        capsule: Expr,
        record: Type,
    ) -> Expr {
        if let Some(index) = self.commonjs_dynamic_import_index(call) {
            return Expr::Intrinsic {
                name: "module.import.cjs".into(),
                args: vec![capsule, self.commonjs_initializer_closure(index, call)],
                r#type: Type::Promise {
                    inner: Box::new(record),
                },
                loc: self.loc(call),
            };
        }
        let target = modules::resolved_dynamic_target(get_source_file_of_node(call), specifier);
        let lazy = (!target.is_nil())
            .then(|| source_file_info(target).file_name.to_string())
            .and_then(|path| self.lazy_modules.get(&path));
        let mut args = vec![capsule];
        let name = if let Some(initializer) = lazy {
            args.push(Expr::Closure {
                fn_name: initializer.clone(),
                captures: vec![],
                r#type: Type::Func {
                    rest: false,
                    params: vec![],
                    ret: Box::new(Type::Void),
                },
                loc: self.loc(call),
            });
            "module.import.lazy"
        } else {
            "module.import.inert"
        };
        Expr::Intrinsic {
            name: name.into(),
            args,
            r#type: Type::Promise {
                inner: Box::new(record),
            },
            loc: self.loc(call),
        }
    }

    pub(super) fn dynamic_import_property(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let awaited = primitives::primitive_source(node.expression());
        if awaited.kind() != SyntaxKind::AwaitExpression {
            return Ok(None);
        }
        let import_call = primitives::primitive_source(awaited.expression());
        if import_call.kind() != SyntaxKind::CallExpression
            || import_call.expression().kind() != SyntaxKind::ImportKeyword
        {
            return Ok(None);
        }
        let args = import_call.arguments().into_iter().collect::<Vec<_>>();
        if modules::json_import_attributes(&args) {
            // Use the ordinary await and property access on the JSON namespace.
            return Ok(None);
        }
        let [specifier] = args.as_slice() else {
            return Err(self.refuse(
                import_call,
                "dynamic import requires one literal module specifier",
            ));
        };
        if !matches!(
            specifier.kind(),
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
        ) {
            return Err(self.refuse(*specifier, "dynamic import specifier must be literal"));
        }
        if !self.is_async_function {
            return Err(self.refuse(awaited, "dynamic import property await requires async code"));
        }
        if builtins::module(specifier.text()) == Some("better-sqlite3") {
            // Recker's `(await import('better-sqlite3')).default`: the import
            // promise keeps Node's scheduling; the namespace's default export
            // is the native Database constructor.
            let loc = self.loc(node);
            let capsule = Expr::UnitLit {
                unit: "undefined",
                r#type: Type::Undefined,
                loc: loc.clone(),
            };
            let promise =
                self.dynamic_import_promise(import_call, *specifier, capsule, Type::Undefined);
            let awaited_import = Expr::Await {
                value: Box::new(promise),
                r#type: Type::Undefined,
                loc: loc.clone(),
            };
            let export = node.name().text().to_string();
            self.better_sqlite_used = true;
            let value = if export == "default" {
                Expr::LibCall {
                    r#fn: "sqlite.betterConstructorValue".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }
            } else {
                Expr::LibCall {
                    r#fn: "dyn.unportedConstruct".into(),
                    args: vec![Expr::DynFrom {
                        value: Box::new(Expr::StrLit {
                            value: format!("better-sqlite3 export {export}"),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    }],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }
            };
            return Ok(Some(Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: awaited_import,
                    loc: loc.clone(),
                }],
                result: Box::new(value),
                r#type: Type::Dyn,
                loc,
            }));
        }
        if dynamic_module_may_export_then(import_call, *specifier) {
            return Err(self.refuse(
                import_call,
                "dynamic import with a then export needs namespace Promise assimilation",
            ));
        }

        let promise_id = self.checker.get_type_at_location(import_call);
        let type_args = self.generic_arguments(promise_id);
        let [namespace_id] = type_args.as_slice() else {
            return Err(self.refuse(import_call, "dynamic import has no namespace type argument"));
        };
        let properties = self.checker.get_properties_of_type(*namespace_id).to_vec();
        if properties
            .iter()
            .any(|symbol| self.checker.sym(*symbol).name.as_ref() == "then")
        {
            return Err(self.refuse(
                import_call,
                "dynamic import with a then export needs namespace Promise assimilation",
            ));
        }
        let export = node.name().text().to_string();
        let Some(mut symbol) = properties
            .iter()
            .copied()
            .find(|symbol| self.checker.sym(*symbol).name.as_ref() == export)
        else {
            return Err(self.refuse(
                node.name(),
                &format!("dynamic import export {export:?} was not resolved"),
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
        if !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && !declaration.parent().flags().contains(NodeFlags::CONST)
        {
            return Err(self.refuse(
                node,
                "dynamic import of mutable export requires a live binding",
            ));
        }
        let class = if !declaration.is_nil() && declaration.kind() == SyntaxKind::ClassDeclaration {
            self.class_value(declaration.name())?
        } else {
            None
        };
        let (export_value, export_type) = if let Some(value) = class {
            let ty = value.ty();
            (value, ty)
        } else if let Some(signature) =
            self.request_function(symbol.0, node, functions::UseKind::Value)?
        {
            let function_type = Type::Func {
                rest: signature.rest,
                params: signature
                    .params
                    .iter()
                    .map(|parameter| parameter.r#type.clone())
                    .collect(),
                ret: Box::new(signature.return_type.clone()),
            };
            (
                Expr::Closure {
                    fn_name: signature.name,
                    captures: vec![],
                    r#type: function_type.clone(),
                    loc: self.loc(node),
                },
                function_type,
            )
        } else {
            let value = self.expression(node.name()).map_err(|error| {
                format!("{error}; while reading dynamic import export {export:?}")
            })?;
            let ty = value.ty();
            (value, ty)
        };
        let shape_id = self.records.len();
        self.records.push(ir::Record {
            id: shape_id,
            fields: vec![ir::Field {
                name: export.clone(),
                r#type: export_type.clone(),
            }],
            declared_order: vec![export.clone()],
            tuple: false,
            index_value: None,
        });
        let record_type = Type::Record { shape_id };
        let capsule = Expr::RecordLit {
            null_prototype: false,
            fields: vec![ir::FieldInit {
                name: export.clone(),
                value: export_value,
                absent: false,
                overflow: false,
            }],
            r#type: record_type.clone(),
            loc: self.loc(import_call),
        };
        let promise =
            self.dynamic_import_promise(import_call, *specifier, capsule, record_type.clone());
        let namespace = Expr::Await {
            value: Box::new(promise),
            r#type: record_type,
            loc: self.loc(awaited),
        };
        Ok(Some(Expr::RecordGet {
            obj: Box::new(namespace),
            shape_id: format!("r{shape_id}"),
            field: export,
            r#type: export_type,
            loc: self.loc(node),
        }))
    }

    /// `import(name)` for a specifier parameter: choose among the literals the
    /// function's call sites pass, each lowered as its planned literal import.
    fn parameter_dynamic_import(
        &mut self,
        node: Node,
        specifier: Node,
        import: parameter_imports::ParameterImport,
    ) -> Result<Expr, String> {
        let files = program::source_files().into_iter().collect::<Vec<_>>();
        let literals = parameter_imports::checked_literals(self.checker, &files, &import)
            .map_err(|reason| self.refuse(node, &reason))?;
        let promise = Type::Promise {
            inner: Box::new(Type::Dyn),
        };
        let name = self.expected_expression(specifier, Type::String)?;
        let mut seen = HashSet::new();
        let literals = literals
            .into_iter()
            .filter(|literal| seen.insert(literal.text().to_string()))
            .collect::<Vec<_>>();
        // Unreachable when every call site is a checked literal; still a
        // faithful module-not-found rejection for the observed specifier.
        let mut chain = Expr::Intrinsic {
            name: "module.import.missing".into(),
            args: vec![name.clone()],
            r#type: promise.clone(),
            loc: self.loc(node),
        };
        for literal in literals.into_iter().rev() {
            let text = literal.text().to_string();
            let key = declarations::Key::of(literal);
            let branch = if let Some(module) = builtins::module(&text) {
                let capsule = self.native_module_namespace_value(node, module)?;
                Expr::Intrinsic {
                    name: "module.import.inert".into(),
                    args: vec![capsule],
                    r#type: promise.clone(),
                    loc: self.loc(node),
                }
            } else if self.unported_lazy_imports.contains(&key) {
                Expr::Intrinsic {
                    name: "module.import.unported".into(),
                    args: vec![Expr::StrLit {
                        value: text.clone(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    }],
                    r#type: promise.clone(),
                    loc: self.loc(node),
                }
            } else if self.missing_dynamic_imports.contains(&key) {
                Expr::Intrinsic {
                    name: "module.import.missing".into(),
                    args: vec![Expr::StrLit {
                        value: text.clone(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    }],
                    r#type: promise.clone(),
                    loc: self.loc(node),
                }
            } else if let Some(index) = self.commonjs_dynamic_import_index(literal) {
                let exports = self.commonjs_exports_value(index, node);
                let exports = self.coerce(exports, Type::Dyn, node)?;
                let target =
                    modules::resolved_dynamic_target(get_source_file_of_node(node), literal);
                let mut namespace_args = vec![exports];
                namespace_args.extend(
                    parameter_imports::commonjs_export_names(target)
                        .into_iter()
                        .map(|name| Expr::StrLit {
                            value: name,
                            r#type: Type::String,
                            loc: self.loc(node),
                        }),
                );
                Expr::Intrinsic {
                    name: "module.import.cjs".into(),
                    args: vec![
                        Expr::Intrinsic {
                            name: "module.cjsNamespace".into(),
                            args: namespace_args,
                            r#type: Type::Dyn,
                            loc: self.loc(node),
                        },
                        self.commonjs_initializer_closure(index, node),
                    ],
                    r#type: promise.clone(),
                    loc: self.loc(node),
                }
            } else {
                return Err(self.refuse(
                    node,
                    &format!(
                        "dynamic import of '{text}' through a specifier parameter was not planned"
                    ),
                ));
            };
            chain = Expr::Ternary {
                cond: Box::new(Expr::StrEq {
                    negated: false,
                    left: Box::new(name.clone()),
                    right: Box::new(Expr::StrLit {
                        value: text,
                        r#type: Type::String,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Bool,
                    loc: self.loc(node),
                }),
                then: Box::new(branch),
                else_: Box::new(chain),
                r#type: promise.clone(),
                loc: self.loc(node),
            };
        }
        Ok(chain)
    }

    pub(super) fn dynamic_import_call(
        &mut self,
        node: Node,
        expected: Option<&Type>,
    ) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::CallExpression
            || node.expression().kind() != SyntaxKind::ImportKeyword
        {
            return Ok(None);
        }
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        if modules::json_import_attributes(&args)
            && let Some(index) = self.commonjs_dynamic_import_index(node)
        {
            // The module initializer owns the JSON value. Read its default
            // export only after it has run, sharing it with require and ESM.
            let exports = self.commonjs_exports_value(index, node);
            let capsule = Expr::Intrinsic {
                name: "module.cjsNamespace".into(),
                args: vec![exports],
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            let ty = expected.cloned().unwrap_or(Type::Dyn);
            let capsule = self.coerce(capsule, ty.clone(), node)?;
            return Ok(Some(
                self.dynamic_import_promise(node, args[0], capsule, ty),
            ));
        }
        let [specifier] = args.as_slice() else {
            return Err(self.refuse(node, "dynamic import requires one literal module specifier"));
        };
        // A target outside the native lazy-evaluation subset (raffel's
        // `import('tsx/esm/api')`) rejects with JSR1031 when the import runs,
        // in every import form (awaited, destructured, then-chained).
        if self
            .unported_lazy_imports
            .contains(&declarations::Key::of(node))
        {
            let text = self
                .static_builtin_import_specifier(*specifier)
                .map(|literal| literal.text().to_string())
                .unwrap_or_else(|| specifier.text().to_string());
            // The namespace never arrives, so no export layout is read.
            let inner = expected
                .filter(|ty| !self.namespace_capsule(ty))
                .cloned()
                .unwrap_or(Type::Dyn);
            return Ok(Some(Expr::Intrinsic {
                name: "module.import.unported".into(),
                args: vec![Expr::StrLit {
                    value: text,
                    r#type: Type::String,
                    loc: self.loc(*specifier),
                }],
                r#type: Type::Promise {
                    inner: Box::new(inner),
                },
                loc: self.loc(node),
            }));
        }
        if self.runtime_file_url_import(*specifier) {
            let inner = expected.cloned().unwrap_or(Type::Dyn);
            let promise = Type::Promise {
                inner: Box::new(inner),
            };
            let url = self.expected_expression(*specifier, Type::String)?;
            let slot = self.construction_local(Type::String, false);
            let path = Expr::LibCall {
                r#fn: "url.fileURLToPathStr".into(),
                args: vec![self.construction_read(&slot, node)],
                r#type: Type::String,
                loc: self.loc(node),
            };
            // Native binaries cannot evaluate arbitrary external JS. Only
            // report a missing module for a path that really is absent.
            let reject = |name: &str| Expr::Intrinsic {
                name: name.into(),
                args: vec![self.construction_read(&slot, node)],
                r#type: promise.clone(),
                loc: self.loc(node),
            };
            return Ok(Some(Expr::Sequence {
                stmts: vec![Stmt::VarDecl {
                    local_id: slot.id.clone(),
                    init: url,
                    loc: self.loc(*specifier),
                }],
                result: Box::new(Expr::Ternary {
                    cond: Box::new(Expr::LibCall {
                        r#fn: "fs.existsSync".into(),
                        args: vec![path],
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    then: Box::new(reject("module.import.unported")),
                    else_: Box::new(reject("module.import.missing")),
                    r#type: promise.clone(),
                    loc: self.loc(node),
                }),
                r#type: promise,
                loc: self.loc(node),
            }));
        }
        if specifier.kind() == SyntaxKind::Identifier
            && let Some(import) = parameter_imports::parameter_import(node)
        {
            return self
                .parameter_dynamic_import(node, *specifier, import)
                .map(Some);
        }
        if specifier.kind() == SyntaxKind::Identifier {
            let awaited = node.parent();
            let declaration = awaited.parent();
            if awaited.kind() != SyntaxKind::AwaitExpression
                || declaration.kind() != SyntaxKind::VariableDeclaration
                || declaration.initializer() != awaited
                || declaration.name().kind() != SyntaxKind::Identifier
            {
                // `netModulePromise = import(moduleName)` cached in a
                // `Promise<any>` and destructured elsewhere (Recker's WHOIS
                // client): the namespace escapes, so it crosses the Promise as
                // a real object. Ported members are callable values; members
                // without a native value form throw JSR1031 when called.
                if let Some(resolved) = self.static_builtin_import_specifier(*specifier)
                    && let Some(module) = builtins::module(resolved.text())
                {
                    let capsule = self.native_module_namespace_value(node, module)?;
                    return Ok(Some(self.dynamic_import_promise(
                        node,
                        resolved,
                        capsule,
                        Type::Dyn,
                    )));
                }
                return Err(self.refuse(
                    *specifier,
                    "dynamic builtin namespace needs a local member-only binding",
                ));
            }
        }
        let resolved_specifier = self
            .static_builtin_import_specifier(*specifier)
            .ok_or_else(|| self.refuse(*specifier, "dynamic import specifier must be literal"))?;
        let specifier = &resolved_specifier;
        if self
            .unported_lazy_imports
            .contains(&declarations::Key::of(node))
        {
            let inner = expected.cloned().unwrap_or(Type::Dyn);
            return Ok(Some(Expr::Intrinsic {
                name: "module.import.unported".into(),
                args: vec![Expr::StrLit {
                    value: specifier.text().to_string(),
                    r#type: Type::String,
                    loc: self.loc(*specifier),
                }],
                r#type: Type::Promise {
                    inner: Box::new(inner),
                },
                loc: self.loc(node),
            }));
        }
        if self
            .missing_dynamic_imports
            .contains(&declarations::Key::of(node))
        {
            let inner = expected.cloned().unwrap_or(Type::Dyn);
            return Ok(Some(Expr::Intrinsic {
                name: "module.import.missing".into(),
                args: vec![Expr::StrLit {
                    value: specifier.text().to_string(),
                    r#type: Type::String,
                    loc: self.loc(*specifier),
                }],
                r#type: Type::Promise {
                    inner: Box::new(inner),
                },
                loc: self.loc(node),
            }));
        }
        if dynamic_module_may_export_then(node, *specifier) {
            return Err(self.refuse(
                node,
                "dynamic import with a then export needs namespace Promise assimilation",
            ));
        }
        // A bare `import("./module.js");` observes module evaluation and
        // rejection scheduling, but never observes the fulfilled namespace.
        // Do not manufacture every export merely to discard it. The shared
        // module-import runtime still owns lazy evaluation, caching and the
        // returned promise; its private payload can therefore be undefined.
        if expected.is_none() && node.parent().kind() == SyntaxKind::ExpressionStatement {
            let capsule = Expr::DynFrom {
                value: Box::new(Expr::UnitLit {
                    unit: "undefined",
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                }),
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            return Ok(Some(self.dynamic_import_promise(
                node,
                *specifier,
                capsule,
                Type::Dyn,
            )));
        }
        let declaration = node.parent().parent();
        let direct_destructuring = node.parent().kind() == SyntaxKind::AwaitExpression
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && declaration.name().kind() == SyntaxKind::ObjectBindingPattern;
        let then_chain = expected.is_none()
            && node.parent().kind() == SyntaxKind::PropertyAccessExpression
            && node.parent().name().text() == "then"
            && node.parent().parent().kind() == SyntaxKind::CallExpression;
        if !direct_destructuring && expected.is_none() && !then_chain {
            return Err(self.refuse(node, "dynamic import requires an observed namespace layout"));
        }
        if !direct_destructuring
            && let Some(module) = builtins::module(specifier.text())
            && let Some(Type::Record { shape_id }) = expected
        {
            // `const [{ basename }, ...] = await Promise.all([import('node:path'), ...])`
            // (Recker's RequestPromise.write): the contextual record is the
            // observed export snapshot; fill it from the native builtin members.
            let record = Type::Record {
                shape_id: *shape_id,
            };
            let fields = self.records[*shape_id].fields.clone();
            let mut values = Vec::with_capacity(fields.len());
            for field in fields {
                let value = match self.native_function_binding_value(node, module, &field.name)? {
                    Some(value) => value,
                    // A member without a native value form (`fs.watch`
                    // as a value) refuses when the import settles: the
                    // awaiting code observes an JSR1031 rejection.
                    None => Expr::LibCall {
                        r#fn: "dyn.unportedConstruct".into(),
                        args: vec![Expr::DynFrom {
                            value: Box::new(Expr::StrLit {
                                value: format!("{module}.{} as an imported value", field.name),
                                r#type: Type::String,
                                loc: self.loc(node),
                            }),
                            r#type: Type::Dyn,
                            loc: self.loc(node),
                        }],
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    },
                };
                values.push(ir::FieldInit {
                    name: field.name.clone(),
                    value: self.coerce(value, field.r#type.clone(), node)?,
                    absent: false,
                    overflow: false,
                });
            }
            let capsule = Expr::RecordLit {
                null_prototype: false,
                fields: values,
                r#type: record.clone(),
                loc: self.loc(node),
            };
            return Ok(Some(
                self.dynamic_import_promise(node, *specifier, capsule, record),
            ));
        }
        if !direct_destructuring && builtins::module(specifier.text()).is_some() {
            // A whole builtin namespace is compile-time routing information:
            // later `namespace.member(...)` calls dispatch through the native
            // module table. The runtime import still owns Promise scheduling,
            // but no declaration-file namespace object needs to be copied.
            let capsule = Expr::UnitLit {
                unit: "undefined",
                r#type: Type::Undefined,
                loc: self.loc(node),
            };
            return Ok(Some(self.dynamic_import_promise(
                node,
                *specifier,
                capsule,
                Type::Undefined,
            )));
        }
        let promise_id = self.checker.get_type_at_location(node);
        let type_args = self.generic_arguments(promise_id);
        let [namespace_id] = type_args.as_slice() else {
            return Err(self.refuse(node, "dynamic import has no namespace type argument"));
        };
        let properties = self.checker.get_properties_of_type(*namespace_id).to_vec();
        if properties
            .iter()
            .any(|symbol| self.checker.sym(*symbol).name.as_ref() == "then")
        {
            return Err(self.refuse(
                node,
                "dynamic import with a then export needs namespace Promise assimilation",
            ));
        }
        if then_chain {
            let then_call = node.parent().parent();
            let Some(callback) = then_call.arguments().into_iter().next() else {
                return Err(self.refuse(node, "dynamic import then-chain requires a callback"));
            };
            if callback.kind() != SyntaxKind::ArrowFunction {
                return Err(self.refuse(
                    callback,
                    "dynamic import then-chain requires an inline arrow callback",
                ));
            }
            let Some(parameter) = callback.parameters().into_iter().next() else {
                return Err(self.refuse(
                    callback,
                    "dynamic import then-chain requires a namespace parameter",
                ));
            };
            let owner = self.symbol(parameter.name());
            let mut pending = vec![callback.body()];
            let mut names = Vec::new();
            while let Some(current) = pending.pop() {
                if current.kind() == SyntaxKind::PropertyAccessExpression
                    && current.expression().kind() == SyntaxKind::Identifier
                    && self.symbol(current.expression()) == owner
                {
                    let name = current.name().text().to_string();
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                current.for_each_child(&mut |child| {
                    pending.push(child);
                    false
                });
            }
            if names.len() != 1 {
                return Err(self.refuse(
                    callback,
                    "dynamic import then-chain requires one observed named export",
                ));
            }
            let export = names.remove(0);
            let Some(mut symbol) = properties
                .iter()
                .copied()
                .find(|symbol| self.checker.sym(*symbol).name.as_ref() == export)
            else {
                return Err(self.refuse(
                    callback,
                    &format!("dynamic import export {export:?} was not resolved"),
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
            let Some(signature) =
                self.request_function(symbol.0, callback, functions::UseKind::Value)?
            else {
                return Err(self.refuse(
                    callback,
                    "dynamic import then-chain export requires a function value",
                ));
            };
            let export_type = Type::Func {
                rest: signature.rest,
                params: signature
                    .params
                    .iter()
                    .map(|parameter| parameter.r#type.clone())
                    .collect(),
                ret: Box::new(signature.return_type.clone()),
            };
            let shape_id = self.records.len();
            self.records.push(ir::Record {
                id: shape_id,
                fields: vec![ir::Field {
                    name: export.clone(),
                    r#type: export_type.clone(),
                }],
                declared_order: vec![export.clone()],
                tuple: false,
                index_value: None,
            });
            let record = Type::Record { shape_id };
            let capsule = Expr::RecordLit {
                null_prototype: false,
                fields: vec![ir::FieldInit {
                    name: export,
                    value: Expr::Closure {
                        fn_name: signature.name,
                        captures: vec![],
                        r#type: export_type,
                        loc: self.loc(node),
                    },
                    absent: false,
                    overflow: false,
                }],
                r#type: record.clone(),
                loc: self.loc(node),
            };
            return Ok(Some(
                self.dynamic_import_promise(node, *specifier, capsule, record),
            ));
        }
        if !direct_destructuring {
            if let Some(namespace) = expected.filter(|ty| self.namespace_capsule(ty)) {
                let target =
                    modules::resolved_dynamic_target(get_source_file_of_node(node), *specifier);
                if target.is_nil() {
                    return Err(self.refuse(
                        node,
                        "dynamic import namespace has no executable module target",
                    ));
                }
                let capsule = self.namespace_value_for_file(target, node);
                return Ok(Some(self.dynamic_import_promise(
                    node,
                    *specifier,
                    capsule,
                    namespace.clone(),
                )));
            }
            let Some(Type::Record { shape_id }) = expected else {
                return Err(self.refuse(
                    node,
                    "contextual dynamic import requires a record namespace layout",
                ));
            };
            let fields = self.records[*shape_id].fields.clone();
            let commonjs = self.commonjs_dynamic_import_index(node);
            let mut values = Vec::with_capacity(fields.len());
            for field in &fields {
                let export = field.name.clone();
                let Some(mut symbol) = properties
                    .iter()
                    .copied()
                    .find(|symbol| self.checker.sym(*symbol).name.as_ref() == export)
                else {
                    return Err(self.refuse(
                        node,
                        &format!("dynamic import export {export:?} was not resolved"),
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
                let export_declaration = self.checker.sym(symbol).value_declaration;
                if !export_declaration.is_nil()
                    && export_declaration.kind() == SyntaxKind::VariableDeclaration
                    && !export_declaration
                        .parent()
                        .flags()
                        .contains(NodeFlags::CONST)
                {
                    return Err(self.refuse(
                        node,
                        "dynamic import of mutable export requires a live binding",
                    ));
                }
                let value = if let Some(index) = commonjs {
                    let exports = self.commonjs_exports_value(index, node);
                    let value = if export == "default" {
                        exports
                    } else {
                        self.dynamic_get(
                            node,
                            exports,
                            Expr::StrLit {
                                value: export.clone(),
                                r#type: Type::String,
                                loc: self.loc(node),
                            },
                        )
                    };
                    self.coerce(value, field.r#type.clone(), node)?
                } else if !export_declaration.is_nil()
                    && export_declaration.kind() == SyntaxKind::ClassDeclaration
                {
                    self.class_value(export_declaration.name())?
                        .ok_or_else(|| {
                            self.refuse(node, "dynamic import class has no native value")
                        })?
                } else if let Some(signature) =
                    self.request_function(symbol.0, node, functions::UseKind::Value)?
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
                        loc: self.loc(node),
                    }
                } else if !export_declaration.is_nil() {
                    self.expression(export_declaration.name())
                        .map_err(|error| {
                            format!("{error}; while reading dynamic import export {export:?}")
                        })?
                } else {
                    return Err(self.refuse(
                        node,
                        "dynamic import export has no native value declaration",
                    ));
                };
                let value = self.coerce(value, field.r#type.clone(), node)?;
                values.push(ir::FieldInit {
                    name: export,
                    value,
                    absent: false,
                    overflow: false,
                });
            }
            let record = Type::Record {
                shape_id: *shape_id,
            };
            let capsule = Expr::RecordLit {
                fields: values,
                null_prototype: false,
                r#type: record.clone(),
                loc: self.loc(node),
            };
            return Ok(Some(
                self.dynamic_import_promise(node, *specifier, capsule, record),
            ));
        }
        let mut fields = Vec::new();
        let mut values = Vec::new();
        let native_module = builtins::module(specifier.text());
        let commonjs = self.commonjs_dynamic_import_index(node);
        for element in declaration.name().elements() {
            if element.kind() != SyntaxKind::BindingElement || !element.dot_dot_dot_token().is_nil()
            {
                return Err(self.refuse(
                    element,
                    "dynamic import destructuring requires named exports",
                ));
            }
            let export = element.property_name_or_name().text().to_string();
            let Some(mut symbol) = properties
                .iter()
                .copied()
                .find(|symbol| self.checker.sym(*symbol).name.as_ref() == export)
            else {
                return Err(self.refuse(
                    element,
                    &format!("dynamic import export {export:?} was not resolved"),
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
            // Node declares Buffer as a var. Destructuring the builtin module
            // snapshots the runtime constructor, including for a renamed
            // binding. Other mutable exports still require live bindings.
            let buffer = native_module == Some("buffer") && export == "Buffer";
            let native = native_module.filter(|module| builtins::source(module, &export).is_some());
            if let Some(module) = native {
                self.bind_native_function(element.name(), module, &export);
            }
            let declaration = self.checker.sym(symbol).value_declaration;
            if !buffer
                && !declaration.is_nil()
                && declaration.kind() == SyntaxKind::VariableDeclaration
                && !declaration.parent().flags().contains(NodeFlags::CONST)
            {
                return Err(self.refuse(
                    element,
                    "dynamic import of mutable export requires a live binding",
                ));
            }
            let class =
                if !declaration.is_nil() && declaration.kind() == SyntaxKind::ClassDeclaration {
                    self.class_value(declaration.name())?
                } else {
                    None
                };
            let value = if let Some(index) = commonjs {
                let exports = self.commonjs_exports_value(index, node);
                let value = if export == "default" {
                    exports
                } else {
                    self.dynamic_get(
                        element,
                        exports,
                        Expr::StrLit {
                            value: export.clone(),
                            r#type: Type::String,
                            loc: self.loc(element),
                        },
                    )
                };
                let expected = self.ty(element.name())?;
                self.coerce(value, expected, element)?
            } else if buffer {
                Expr::Intrinsic {
                    name: "global.bufferConstructor".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: self.loc(element),
                }
            } else if native.is_some() {
                // Native imports are statically dispatched at their direct call
                // sites. The inert namespace capsule still crosses the Promise
                // boundary so destructuring keeps import()'s async ordering;
                // using the function as a first-class value is refused by the
                // ordinary native-callable value rules.
                Expr::DynFrom {
                    value: Box::new(Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: self.loc(element),
                    }),
                    r#type: Type::Dyn,
                    loc: self.loc(element),
                }
            } else if let Some(module) = native_module
                && !matches!(
                    element.name().kind(),
                    SyntaxKind::ObjectBindingPattern | SyntaxKind::ArrayBindingPattern
                )
            {
                // `const { Readable } = await import('stream')` (Recker's
                // client): a builtin member with no native value form rejects
                // the import with JSR1031 when it settles.
                Expr::LibCall {
                    r#fn: "dyn.unportedConstruct".into(),
                    args: vec![Expr::DynFrom {
                        value: Box::new(Expr::StrLit {
                            value: format!("{module}.{export} as an imported value"),
                            r#type: Type::String,
                            loc: self.loc(element),
                        }),
                        r#type: Type::Dyn,
                        loc: self.loc(element),
                    }],
                    r#type: Type::Dyn,
                    loc: self.loc(element),
                }
            } else if let Some(value) = class {
                value
            } else if let Some(signature) =
                self.request_function(symbol.0, element, functions::UseKind::Value)?
            {
                let ty = Type::Func {
                    rest: signature.rest,
                    params: signature
                        .params
                        .iter()
                        .map(|param| param.r#type.clone())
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
                    format!("{error}; while reading dynamic import export {export:?}")
                })?
            } else {
                return Err(self.refuse(
                    element,
                    "dynamic import export has no native value declaration",
                ));
            };
            let ty = value.ty();
            fields.push(ir::Field {
                name: export.clone(),
                r#type: ty.clone(),
            });
            values.push(ir::FieldInit {
                name: export,
                value,
                absent: false,
                overflow: false,
            });
        }
        let shape_id = self.records.len();
        let declared_order = fields.iter().map(|field| field.name.clone()).collect();
        fields.sort_by(|left, right| left.name.cmp(&right.name));
        self.records.push(ir::Record {
            id: shape_id,
            fields,
            declared_order,
            tuple: false,
            index_value: None,
        });
        let record = Type::Record { shape_id };
        let capsule = Expr::RecordLit {
            fields: values,
            null_prototype: false,
            r#type: record.clone(),
            loc: self.loc(node),
        };
        Ok(Some(
            self.dynamic_import_promise(node, *specifier, capsule, record),
        ))
    }

    /// A Promise.all entry that yields either a plain value or a promise
    /// (`!closed && agent.close()` in undici's EnvHttpProxyAgent): box the
    /// outcome, apply Promise.resolve, and view it as the slot's promise.
    fn promise_all_either_entry(
        &mut self,
        element: Node,
        expected: &Type,
    ) -> Result<Option<Expr>, String> {
        let source = primitives::primitive_source(element);
        let either = source.kind() == SyntaxKind::ConditionalExpression
            || (source.kind() == SyntaxKind::BinaryExpression
                && matches!(
                    source.operator_token().kind(),
                    SyntaxKind::AmpersandAmpersandToken
                        | SyntaxKind::BarBarToken
                        | SyntaxKind::QuestionQuestionToken
                ));
        if !either {
            // `Promise.all([1, load()])`: a plain entry is already resolved.
            let Type::Promise { inner } = expected else {
                return Ok(None);
            };
            let plain = match self.ty(element) {
                Ok(
                    ty @ (Type::String
                    | Type::F64
                    | Type::Bool
                    | Type::Bigint
                    | Type::Null
                    | Type::Undefined
                    | Type::Array { .. }
                    | Type::Map { .. }
                    | Type::Set { .. }
                    | Type::Bytes { .. }
                    | Type::Record { .. }
                    | Type::Object { .. }),
                ) => ty,
                _ => return Ok(None),
            };
            self.refuse_thenable(&plain, element)?;
            let value = self.expected_expression(element, (**inner).clone())?;
            if value.ty() != **inner {
                return Ok(None);
            }
            return Ok(Some(Expr::Intrinsic {
                name: "promise.resolve".into(),
                args: vec![value],
                r#type: expected.clone(),
                loc: self.loc(element),
            }));
        }
        let value = self.expected_expression(element, Type::Dyn)?;
        let resolved = Expr::Intrinsic {
            name: "promise.resolve".into(),
            args: vec![value],
            r#type: Type::Promise {
                inner: Box::new(Type::Dyn),
            },
            loc: self.loc(element),
        };
        Ok(Some(self.coerce(resolved, expected.clone(), element)?))
    }

    pub(super) fn promise_new_expected(
        &mut self,
        node: Node,
        expected: Option<Type>,
    ) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::NewExpression {
            return Ok(None);
        }
        let callee = primitives::primitive_source(node.expression());
        if callee.kind() != SyntaxKind::Identifier {
            return Ok(None);
        }
        let symbol = self.symbol(callee);
        if symbol == 0
            || self.checker.sym(SymbolId(symbol)).name.as_ref() != "Promise"
            || !self.standard_promise(SymbolId(symbol))
        {
            return Ok(None);
        }
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        let [executor] = args.as_slice() else {
            return Err(self.refuse(node, "Promise constructor requires one executor"));
        };
        // `await new Promise<T | null>(...)` in an async generator can be
        // lowered against a non-Promise expectation (the awaited slot's view):
        // construct the expression's own Promise and coerce it afterwards.
        let (result, view) = match expected {
            Some(ty @ Type::Promise { .. }) => (ty, None),
            Some(other) => (self.ty(node)?, Some(other)),
            None => (self.ty(node)?, None),
        };
        // A payload with no closed layout (`WebSocketMessage` with a
        // `string | Uint8Array | ArrayBuffer | Blob` field) erases the whole
        // expression: the promise is still an owning native handle whose
        // payload is checked by the awaiting consumer.
        let (result, view) = if matches!(result, Type::Promise { .. }) {
            (result, view)
        } else if result == Type::Dyn {
            (
                Type::Promise {
                    inner: Box::new(Type::Dyn),
                },
                view.or(Some(Type::Dyn)),
            )
        } else {
            (result, view)
        };
        let Type::Promise { .. } = &result else {
            return Err(self.refuse(node, "Promise constructor needs a native Promise contract"));
        };
        // JavaScript ignores the Promise executor's return value, but an
        // `async` executor still has a real Promise<void> implementation ABI.
        // Preserve that ABI while keeping ordinary executors on the standard
        // void contract; `promise.construct` discards either call result.
        let executor_return = if executor.modifier_flags().intersects(ModifierFlags::ASYNC) {
            Type::Promise {
                inner: Box::new(Type::Void),
            }
        } else {
            Type::Void
        };
        let executor_type = Type::Func {
            rest: false,
            // Resolve/reject are native callable values. Keeping their slots
            // dynamic preserves JavaScript function identity and routes calls
            // through the standard native dispatcher.
            params: vec![Type::Dyn, Type::Dyn],
            ret: Box::new(executor_return),
        };
        let executor = self.expected_expression(*executor, executor_type)?;
        let constructed = Expr::LibCall {
            r#fn: "promise.construct".into(),
            args: vec![executor],
            r#type: result,
            loc: self.loc(node),
        };
        Ok(Some(match view {
            Some(view) => self.coerce(constructed, view, node)?,
            None => constructed,
        }))
    }

    /// The native protected continuation accepts a straight-line try body in
    /// an async function, with a literal catch result and no finalizer.
    pub(super) fn protected_linear_body(&self, body: Node) -> bool {
        if body.kind() != SyntaxKind::Block {
            return false;
        }
        let region = body.parent();
        if region.kind() != SyntaxKind::TryStatement
            || region.try_block() != body
            || !region.finally_block().is_nil()
            || region.catch_clause().is_nil()
            || !region.catch_clause().variable_declaration().is_nil()
        {
            return false;
        }
        let outer = region.parent();
        let owner = outer.parent();
        let statements = body.statements().into_iter().collect::<Vec<_>>();
        let catches = region
            .catch_clause()
            .block()
            .statements()
            .into_iter()
            .collect::<Vec<_>>();
        let owner_is_async = outer.kind() == SyntaxKind::Block
            && matches!(
                owner.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
            )
            && owner.modifier_flags().intersects(ModifierFlags::ASYNC);
        let outer_statements = outer.statements().into_iter().collect::<Vec<_>>();
        let standard_return = owner_is_async
            && outer_statements.as_slice() == [region]
            && statements
                .last()
                .is_some_and(|s| s.kind() == SyntaxKind::ReturnStatement)
            && statements
                .iter()
                .take(statements.len().saturating_sub(1))
                .all(|s| {
                    matches!(
                        s.kind(),
                        SyntaxKind::VariableStatement
                            | SyntaxKind::ExpressionStatement
                            | SyntaxKind::EmptyStatement
                    )
                })
            && catches.len() == 1
            && catches[0].kind() == SyntaxKind::ReturnStatement
            && !catches[0].expression().is_nil()
            && matches!(
                primitives::primitive_source(catches[0].expression()).kind(),
                SyntaxKind::NumericLiteral
                    | SyntaxKind::StringLiteral
                    | SyntaxKind::TrueKeyword
                    | SyntaxKind::FalseKeyword
            );
        let protected_exit = owner_is_async
            && catches.is_empty()
            && statements.iter().all(|statement| {
                matches!(
                    statement.kind(),
                    SyntaxKind::VariableStatement
                        | SyntaxKind::ExpressionStatement
                        | SyntaxKind::EmptyStatement
                )
            })
            && outer_statements
                .iter()
                .position(|statement| *statement == region)
                .is_some_and(|index| {
                    outer_statements[..index].iter().all(|statement| {
                        matches!(
                            statement.kind(),
                            SyntaxKind::VariableStatement
                                | SyntaxKind::ExpressionStatement
                                | SyntaxKind::EmptyStatement
                        )
                    }) && outer_statements[index + 1..] == [*outer_statements.last().unwrap()]
                        && outer_statements.last().is_some_and(|statement| {
                            if statement.kind() != SyntaxKind::ExpressionStatement {
                                return false;
                            }
                            let call = primitives::primitive_source(statement.expression());
                            let callee = primitives::primitive_source(call.expression());
                            call.kind() == SyntaxKind::CallExpression
                                && callee.kind() == SyntaxKind::PropertyAccessExpression
                                && callee.name().text() == "exit"
                                && primitives::primitive_source(callee.expression()).kind()
                                    == SyntaxKind::Identifier
                                && primitives::primitive_source(callee.expression()).text()
                                    == "process"
                        })
                });
        standard_return || protected_exit
    }
    /// Resume before looking up and invoking a zero-argument string method.
    pub(super) fn nested_await_string_method_return(
        &mut self,
        statement: Node,
        result: &Type,
    ) -> Result<Option<Vec<Stmt>>, String> {
        let call = primitives::primitive_source(statement.expression());
        if call.kind() != SyntaxKind::CallExpression || !call.arguments().is_empty() {
            return Ok(None);
        }
        let member = primitives::primitive_source(call.expression());
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !member.question_dot_token().is_nil()
        {
            return Ok(None);
        }
        let await_node = primitives::primitive_source(member.expression());
        if await_node.kind() != SyntaxKind::AwaitExpression {
            return Ok(None);
        }
        let method = member.name().text();
        if !matches!(
            method,
            "trim" | "trimStart" | "trimEnd" | "toLowerCase" | "toUpperCase"
        ) {
            return Ok(None);
        }
        let symbol = self.symbol(member.name());
        if !self.primitive_symbol(symbol, method, Some("String")) {
            return Ok(None);
        }
        let body = statement.parent();
        let function = body.parent();
        let statements = body.statements().into_iter().collect::<Vec<_>>();
        if *result != Type::String
            || body.kind() != SyntaxKind::Block
            || !matches!(
                function.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
            )
            || !function.modifier_flags().intersects(ModifierFlags::ASYNC)
            || statements.last() != Some(&statement)
            || !statements
                .iter()
                .take(statements.len().saturating_sub(1))
                .all(|item| {
                    matches!(
                        item.kind(),
                        SyntaxKind::VariableStatement
                            | SyntaxKind::ExpressionStatement
                            | SyntaxKind::EmptyStatement
                    )
                })
        {
            return Err(self.refuse(
                call,
                "awaited string method requires a terminal straight-line async return",
            ));
        }
        let awaited = self.terminal_await(await_node, &Type::String)?;
        let resumed = self.construction_local(Type::String, false);
        Ok(Some(vec![
            Stmt::VarDecl {
                local_id: resumed.id.clone(),
                init: awaited,
                loc: self.loc(await_node),
            },
            Stmt::Return {
                value: Some(Expr::StringIntrinsic {
                    method: method.into(),
                    receiver: Box::new(self.construction_read(&resumed, await_node)),
                    args: vec![],
                    r#type: Type::String,
                    loc: self.loc(call),
                }),
                loc: self.loc(statement),
            },
        ]))
    }
    /// Evaluate the function reference before suspending, then invoke that
    /// same function with the resolved argument in the continuation.
    pub(super) fn nested_await_call_return(
        &mut self,
        statement: Node,
        result: &Type,
    ) -> Result<Option<Vec<Stmt>>, String> {
        let call = primitives::primitive_source(statement.expression());
        if call.kind() != SyntaxKind::CallExpression
            || call.expression().kind() != SyntaxKind::Identifier
        {
            return Ok(None);
        }
        let args = call.arguments().into_iter().collect::<Vec<_>>();
        if args.len() != 1
            || primitives::primitive_source(args[0]).kind() != SyntaxKind::AwaitExpression
        {
            return Ok(None);
        }
        let body = statement.parent();
        let statements = body.statements().into_iter().collect::<Vec<_>>();
        // Switch clauses run in the same async continuation as an if
        // branch. A terminal return cannot fall through to the next case.
        let straight_line_body = match body.kind() {
            SyntaxKind::CaseClause | SyntaxKind::DefaultClause => true,
            SyntaxKind::Block => matches!(
                body.parent().kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
                    | SyntaxKind::IfStatement
                    | SyntaxKind::CaseClause
                    | SyntaxKind::DefaultClause
            ),
            _ => false,
        };
        let straight_line = straight_line_body
            && statements.last() == Some(&statement)
            && statements
                .iter()
                .take(statements.len().saturating_sub(1))
                .all(|item| {
                    matches!(
                        item.kind(),
                        SyntaxKind::VariableStatement
                            | SyntaxKind::ExpressionStatement
                            | SyntaxKind::EmptyStatement
                    )
                });
        if !self.is_async_function || !(body.kind() == SyntaxKind::IfStatement || straight_line) {
            return Err(self.refuse(call, "await in a call requires an async return"));
        }
        let callee = self.expression(call.expression())?;
        if parameter_abi::is_javascript(call) && callee.ty() == Type::Dyn && *result != Type::Void {
            // Resolve the identifier once before suspension. The binding may
            // change while the argument is pending. Adopt the actual result.
            let await_node = primitives::primitive_source(args[0]);
            let awaited = self.terminal_await(await_node, &Type::Dyn)?;
            let target = self.construction_local(Type::Dyn, false);
            let resumed = self.construction_local(Type::Dyn, false);
            let invoked = Expr::DynCall {
                callee: Box::new(self.construction_read(&target, call.expression())),
                callee_name: call.expression().text().into(),
                args: vec![self.construction_read(&resumed, await_node)],
                r#type: Type::Dyn,
                loc: self.loc(call),
            };
            let resolved = Expr::Intrinsic {
                name: "promise.resolve".into(),
                args: vec![invoked],
                r#type: Type::Promise {
                    inner: Box::new(Type::Dyn),
                },
                loc: self.loc(call),
            };
            let settled = Expr::Await {
                value: Box::new(resolved),
                r#type: Type::Dyn,
                loc: self.loc(call),
            };
            let continuation = vec![
                Stmt::VarDecl {
                    local_id: target.id.clone(),
                    init: callee,
                    loc: self.loc(call.expression()),
                },
                Stmt::VarDecl {
                    local_id: resumed.id.clone(),
                    init: awaited,
                    loc: self.loc(await_node),
                },
                Stmt::Return {
                    value: Some(self.coerce(settled, result.clone(), call)?),
                    loc: self.loc(statement),
                },
            ];
            return Ok(Some(
                if matches!(
                    body.kind(),
                    SyntaxKind::CaseClause | SyntaxKind::DefaultClause
                ) {
                    vec![Stmt::Block {
                        body: continuation,
                        loc: self.loc(statement),
                    }]
                } else {
                    continuation
                },
            ));
        }
        let Type::Func {
            params,
            ret,
            rest: false,
        } = callee.ty()
        else {
            return Err(self.refuse(call, "await in a call requires a fixed native function"));
        };
        // A synchronous record can cross the async return boundary without
        // another suspension. A promise or thenable would require adoption,
        // and an erased result does not prove what the callee returned.
        let plain_record = |ty: &Type| {
            matches!(ty, Type::Record { shape_id }
                if !self.records[*shape_id].tuple
                    && self.records[*shape_id].index_value.is_none()
                    && !self.callables.contains_key(shape_id)
                    && !self.enum_shape(*shape_id)
                    && !self.namespace_capsule(ty))
        };
        // `return toHex(await hash.digest())` in an erased async method: the
        // callee's value is adapted after it runs, so any represented result
        // that is not a thenable can settle the erased promise.
        let compatible = *ret == *result
            || (parameter_abi::is_javascript(call) && (*result == Type::Dyn || *ret == Type::Dyn))
            || (plain_record(&ret)
                && (*result == Type::Dyn
                    || (plain_record(result)
                        && ir::record_views::view_pairs(
                            &ret,
                            result,
                            &self.records,
                            &self.unions,
                        )
                        .is_some())));
        if params.is_empty() || *result == Type::Void || !compatible {
            return Err(self.refuse(
                call,
                &format!(
                    "await in a call requires a matching argument and a represented result ({} parameters, callee returns {}, async result {})",
                    params.len(),
                    self.contextual_type_description(&ret),
                    self.contextual_type_description(result),
                ),
            ));
        }
        if *ret != *result {
            self.refuse_thenable(&ret, call)?;
        }
        let await_node = primitives::primitive_source(args[0]);
        let awaited = self.terminal_await(await_node, &params[0])?;
        let target = self.construction_local(callee.ty(), false);
        let resumed = self.construction_local(params[0].clone(), false);
        // Match ordinary calls with omitted trailing arguments. Defaults
        // execute in the callee after the first argument has settled.
        let mut call_args = vec![self.construction_read(&resumed, await_node)];
        for ty in &params[1..] {
            if *ty != Type::Dyn && self.undefined_tag(ty).is_none() {
                return Err(self.refuse(call, "omitted argument has no undefined representation"));
            }
            call_args.push(self.undefined_return(ty.clone(), call)?);
        }
        // The indirect call keeps the callee's exact ABI. Adapt its value
        // only after the awaited argument has settled and the call has run.
        let invoked = Expr::CallValue {
            callee: Box::new(self.construction_read(&target, call.expression())),
            args: call_args,
            r#type: *ret,
            loc: self.loc(call),
        };
        let continuation = vec![
            Stmt::VarDecl {
                local_id: target.id.clone(),
                init: callee,
                loc: self.loc(call.expression()),
            },
            Stmt::VarDecl {
                local_id: resumed.id.clone(),
                init: awaited,
                loc: self.loc(await_node),
            },
            Stmt::Return {
                value: Some(self.coerce(invoked, result.clone(), call)?),
                loc: self.loc(statement),
            },
        ];
        // A direct case return introduces temporary locals that belong
        // only to its continuation, outside the shared switch scope.
        if matches!(
            body.kind(),
            SyntaxKind::CaseClause | SyntaxKind::DefaultClause
        ) {
            Ok(Some(vec![Stmt::Block {
                body: continuation,
                loc: self.loc(statement),
            }]))
        } else {
            Ok(Some(continuation))
        }
    }
    /// Split one awaited operand from a terminal arithmetic/string return.
    /// The left operand is snapshotted before suspension when it precedes
    /// the await; a right operand is evaluated only after resumption.
    pub(super) fn nested_await_return(
        &mut self,
        statement: Node,
        result: &Type,
    ) -> Result<Option<Vec<Stmt>>, String> {
        let expression = primitives::primitive_source(statement.expression());
        if let Some(value) = self.terminal_nullish_await(expression, result)? {
            return Ok(Some(vec![Stmt::Return {
                value: Some(value),
                loc: self.loc(statement),
            }]));
        }
        if expression.kind() != SyntaxKind::BinaryExpression {
            return Ok(None);
        }
        let left = primitives::primitive_source(expression.left());
        let right = primitives::primitive_source(expression.right());
        let left_await = left.kind() == SyntaxKind::AwaitExpression;
        let right_await = right.kind() == SyntaxKind::AwaitExpression;
        if !left_await && !right_await {
            return Ok(None);
        }
        let op = match expression.operator_token().kind() {
            SyntaxKind::PlusToken => "+",
            SyntaxKind::MinusToken => "-",
            SyntaxKind::AsteriskToken => "*",
            SyntaxKind::SlashToken => "/",
            SyntaxKind::PercentToken => "%",
            _ => return Ok(None),
        };
        let string_addition = *result == Type::String && op == "+";
        let numeric = *result == Type::F64;
        let body = statement.parent();
        let function = body.parent();
        let statements = body.statements().into_iter().collect::<Vec<_>>();
        if left_await == right_await
            || (!numeric && !string_addition)
            || body.kind() != SyntaxKind::Block
            || !matches!(
                function.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
            )
            || !function.modifier_flags().intersects(ModifierFlags::ASYNC)
            || statements.last() != Some(&statement)
        {
            return Err(self.refuse(expression, "nested await requires one represented operand in a terminal straight-line async return"));
        }
        let (await_node, other_node) = if left_await {
            (left, right)
        } else {
            (right, left)
        };
        let awaited_type = if string_addition {
            self.ty(await_node)?
        } else {
            Type::F64
        };
        let other = if string_addition {
            self.expression(other_node)?
        } else {
            self.expected_expression(other_node, Type::F64)?
        };
        let other_type = other.ty();
        let awaited = self.terminal_await(await_node, &awaited_type)?;
        let resumed = self.construction_local(awaited_type, false);
        let mut body = Vec::new();
        let other = if right_await {
            let snapshot = self.construction_local(other_type, false);
            body.push(Stmt::VarDecl {
                local_id: snapshot.id.clone(),
                init: other,
                loc: self.loc(other_node),
            });
            self.construction_read(&snapshot, other_node)
        } else {
            other
        };
        body.push(Stmt::VarDecl {
            local_id: resumed.id.clone(),
            init: awaited,
            loc: self.loc(await_node),
        });
        let resumed = self.construction_read(&resumed, await_node);
        let (left, right) = if left_await {
            (resumed, other)
        } else {
            (other, resumed)
        };
        let value = if string_addition {
            self.string_addition(left, right, expression)?
        } else {
            Expr::Bin {
                op: op.into(),
                left: Box::new(left),
                right: Box::new(right),
                r#type: Type::F64,
                loc: self.loc(expression),
            }
        };
        body.push(Stmt::Return {
            value: Some(value),
            loc: self.loc(statement),
        });
        Ok(Some(body))
    }

    pub(super) fn terminal_nullish_await(
        &mut self,
        expression: Node,
        result: &Type,
    ) -> Result<Option<Expr>, String> {
        let expression = primitives::primitive_source(expression);
        if expression.kind() != SyntaxKind::BinaryExpression
            || expression.operator_token().kind() != SyntaxKind::QuestionQuestionToken
        {
            return Ok(None);
        }
        let awaited = primitives::primitive_source(expression.left());
        let fallback = primitives::primitive_source(expression.right());
        if awaited.kind() != SyntaxKind::AwaitExpression
            || fallback.kind() != SyntaxKind::NullKeyword
            || self.ty(awaited)? != *result
        {
            return Ok(None);
        }
        self.terminal_await(awaited, result).map(Some)
    }

    /// One suspension followed by a simple return can use an owning frame.
    pub(super) fn simple_await_local(&mut self, node: Node) -> bool {
        self.simple_await_declaration(node.parent())
    }
    pub(super) fn simple_await_declaration(&mut self, declaration: Node) -> bool {
        if declaration.kind() != SyntaxKind::VariableDeclaration {
            return false;
        }
        let list = declaration.parent();
        let statement = list.parent();
        let body = statement.parent();
        let function = body.parent();
        if list.declarations().nodes().len() == 1 && self.protected_linear_body(body) {
            return true;
        }
        if declaration.name().kind() != SyntaxKind::Identifier {
            return false;
        }
        if statement.kind() == SyntaxKind::VariableStatement
            && body.kind() == SyntaxKind::Block
            && function.kind() == SyntaxKind::TryStatement
            && function.try_block() == body
            && function.finally_block().is_nil()
            && !function.catch_clause().is_nil()
            && function.catch_clause().variable_declaration().is_nil()
            && list.declarations().nodes().len() == 1
        {
            let outer = function.parent();
            let owner = outer.parent();
            let statements = body.statements().into_iter().collect::<Vec<_>>();
            let catches = function
                .catch_clause()
                .block()
                .statements()
                .into_iter()
                .collect::<Vec<_>>();
            let fallback = catches
                .first()
                .filter(|item| {
                    item.kind() == SyntaxKind::ReturnStatement && !item.expression().is_nil()
                })
                .map(|item| primitives::primitive_source(item.expression()));
            if outer.kind() == SyntaxKind::Block
                && matches!(
                    owner.kind(),
                    SyntaxKind::FunctionDeclaration
                        | SyntaxKind::FunctionExpression
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::MethodDeclaration
                )
                && owner.modifier_flags().intersects(ModifierFlags::ASYNC)
                && outer
                    .statements()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .as_slice()
                    == [function]
                && statements.len() == 2
                && statements[0] == statement
                && statements[1].kind() == SyntaxKind::ReturnStatement
                && !statements[1].expression().is_nil()
                && statements[1].expression().kind() == SyntaxKind::AwaitExpression
                && catches.len() == 1
                && fallback.is_some_and(|item| {
                    matches!(
                        item.kind(),
                        SyntaxKind::NumericLiteral
                            | SyntaxKind::StringLiteral
                            | SyntaxKind::TrueKeyword
                            | SyntaxKind::FalseKeyword
                    )
                })
            {
                return true;
            }
        }
        if statement.kind() != SyntaxKind::VariableStatement
            || body.kind() != SyntaxKind::Block
            || !matches!(
                function.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ArrowFunction
                    | SyntaxKind::MethodDeclaration
            )
            || !function.modifier_flags().intersects(ModifierFlags::ASYNC)
            || list.declarations().nodes().len() != 1
        {
            return false;
        }
        let statements = body.statements().into_iter().collect::<Vec<_>>();
        let Some(index) = statements.iter().position(|item| *item == statement) else {
            return false;
        };
        if statements.len() <= index + 1
            || statements
                .last()
                .is_none_or(|item| item.kind() != SyntaxKind::ReturnStatement)
            || !statements[..index].iter().all(|item| {
                matches!(
                    item.kind(),
                    SyntaxKind::VariableStatement
                        | SyntaxKind::ExpressionStatement
                        | SyntaxKind::EmptyStatement
                        | SyntaxKind::IfStatement
                )
            })
        {
            return false;
        }
        fn supported(lowerer: &mut Lowerer<'_>, node: Node) -> bool {
            match node.kind() {
                SyntaxKind::Identifier => {
                    lowerer.symbol(node) != 0
                        && matches!(
                            lowerer.ty(node),
                            Ok(Type::Dyn
                                | Type::F64
                                | Type::String
                                | Type::Record { .. }
                                | Type::Object { .. })
                        )
                }
                SyntaxKind::NumericLiteral
                | SyntaxKind::StringLiteral
                | SyntaxKind::TrueKeyword
                | SyntaxKind::FalseKeyword => true,
                SyntaxKind::ParenthesizedExpression => supported(lowerer, node.expression()),
                SyntaxKind::PropertyAccessExpression if node.question_dot_token().is_nil() => {
                    supported(lowerer, node.expression())
                }
                SyntaxKind::BinaryExpression
                    if matches!(
                        node.operator_token().kind(),
                        SyntaxKind::PlusToken
                            | SyntaxKind::MinusToken
                            | SyntaxKind::AsteriskToken
                            | SyntaxKind::SlashToken
                            | SyntaxKind::PercentToken
                    ) =>
                {
                    supported(lowerer, node.left()) && supported(lowerer, node.right())
                }
                SyntaxKind::CallExpression => {
                    let callee = primitives::primitive_source(node.expression());
                    let arguments = node.arguments().into_iter().collect::<Vec<_>>();
                    if arguments.len() != 1 || arguments[0].kind() == SyntaxKind::SpreadElement {
                        return false;
                    }
                    let source = lowerer.checker.get_type_at_location(callee);
                    lowerer.number_parser_type(source).is_some() && supported(lowerer, arguments[0])
                }
                _ => false,
            }
        }
        for item in &statements[index + 1..statements.len() - 1] {
            if item.kind() != SyntaxKind::ExpressionStatement {
                return false;
            }
            let effect = item.expression();
            if effect.kind() == SyntaxKind::BinaryExpression
                && effect.operator_token().kind() == SyntaxKind::EqualsToken
            {
                let left = effect.left();
                let target = match left.kind() {
                    SyntaxKind::Identifier => supported(self, left),
                    SyntaxKind::PropertyAccessExpression => {
                        matches!(self.ty(left.expression()), Ok(Type::Record { .. }))
                            && supported(self, left.expression())
                    }
                    _ => false,
                };
                if !target || !supported(self, effect.right()) {
                    return false;
                }
            } else if effect.kind() != SyntaxKind::CallExpression
                || self
                    .ambient_console_member(effect.expression())
                    .or_else(|| self.declared_console_call_member(effect.expression()))
                    .is_none()
                || !effect
                    .arguments()
                    .into_iter()
                    .all(|arg| supported(self, arg))
            {
                return false;
            }
        }
        supported(self, statements.last().unwrap().expression())
    }

    /// Both an expression-bodied async arrow and an explicit return adopt
    /// the live promise arm of T | Promise<T>. Project only after settlement.
    pub(super) fn async_union_return(
        &mut self,
        node: Node,
        result: &Type,
    ) -> Result<Option<Expr>, String> {
        let Ok(Type::Union { union_id }) = self.ty(node) else {
            return Ok(None);
        };
        if !self.unions[union_id]
            .arms
            .iter()
            .any(|arm| matches!(arm, Type::Promise { .. }))
        {
            return Ok(None);
        }
        let value = self.expression(node)?;
        self.refuse_namespace_thenable(&value.ty())?;
        let value = self.coerce(value, Type::Dyn, node)?;
        if self.generator.is_none() {
            return Ok(Some(self.returned_promise(value, result, node)));
        }
        let promise = Expr::Intrinsic {
            name: "promise.resolve".into(),
            args: vec![value],
            r#type: Type::Promise {
                inner: Box::new(Type::Dyn),
            },
            loc: self.loc(node),
        };
        let awaited = Expr::Await {
            value: Box::new(promise),
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        self.coerce(awaited, result.clone(), node).map(Some)
    }

    /// The result of `return promise` in an async body. A function resolves its
    /// own promise with it, while a generator awaits it before it completes.
    pub(super) fn returned_promise(&self, value: Expr, result: &Type, node: Node) -> Expr {
        let loc = self.loc(node);
        if self.generator.is_some() {
            return Expr::Await {
                value: Box::new(value),
                r#type: result.clone(),
                loc,
            };
        }
        Expr::Intrinsic {
            name: "promise.adopt".into(),
            args: vec![value],
            r#type: result.clone(),
            loc,
        }
    }

    pub(super) fn terminal_await(&mut self, node: Node, result: &Type) -> Result<Expr, String> {
        if node.is_nil() {
            return Err(self.refuse(node, "await continuation lost its syntax node"));
        }
        let discarded = node.parent().kind() == SyntaxKind::ExpressionStatement;
        self.await_operand(node, node.expression(), result, discarded)
    }

    /// Awaits what `operand` evaluates to on behalf of `node`.
    pub(super) fn await_operand(
        &mut self,
        node: Node,
        operand: Node,
        result: &Type,
        discarded: bool,
    ) -> Result<Expr, String> {
        if operand.is_nil() {
            return Err(self.refuse(node, "await continuation has no operand"));
        }
        let dynamic_import = operand.kind() == SyntaxKind::CallExpression
            && operand.expression().kind() == SyntaxKind::ImportKeyword;
        // In `cond ? await import("./mod") : null` the surrounding expression
        // is a nullable union, but the import branch itself still resolves to
        // the namespace arm. Build the namespace Promise with that concrete
        // arm and let the ordinary post-await coercion wrap it back into the
        // contextual union.
        let import_result = if dynamic_import && let Type::Union { union_id } = result {
            let present = self.unions[*union_id]
                .arms
                .iter()
                .filter(|arm| !matches!(arm, Type::Null | Type::Undefined | Type::Void))
                .cloned()
                .collect::<Vec<_>>();
            match present.as_slice() {
                [present] => present.clone(),
                _ => result.clone(),
            }
        } else {
            result.clone()
        };
        let mut promise = if dynamic_import {
            self.dynamic_import_call(operand, Some(&import_result))?
                .ok_or_else(|| self.refuse(operand, "dynamic import was not lowered"))?
        } else if let Some(value) = self.promise_call_expected(
            operand,
            Some(Type::Promise {
                inner: Box::new(if matches!(result, Type::Undefined | Type::Void) {
                    Type::Void
                } else {
                    result.clone()
                }),
            }),
        )? {
            value
        } else {
            self.expression(operand)?
        };
        if !matches!(promise.ty(), Type::Promise { .. } | Type::Dyn) {
            // ECMAScript await performs PromiseResolve even when the operand
            // is an ordinary value or a T | Promise<T> union. Route that
            // owning value through NativeValue: an existing Promise keeps its
            // identity, while a plain value becomes an already-fulfilled one.
            // A thenable's `then` runs from there in its own job.
            self.refuse_namespace_thenable(&promise.ty())?;
            self.defer_erased_thenable_methods(&promise.ty());
            self.materialize_erased_symbol_methods(&promise.ty())?;
            promise = self.coerce(promise, Type::Dyn, operand)?;
        }
        if promise.ty() == Type::Dyn {
            // JavaScript `await` first performs PromiseResolve: a native
            // Promise is adopted, while an ordinary value becomes an already
            // fulfilled Promise. Keep that operation explicit for erased
            // method results instead of requiring their storage to expose a
            // typed Promise ABI before the suspension boundary.
            promise = Expr::Intrinsic {
                name: "promise.resolve".into(),
                args: vec![promise],
                r#type: Type::Promise {
                    inner: Box::new(Type::Dyn),
                },
                loc: self.loc(operand),
            };
        }
        if discarded {
            let Type::Promise { inner } = promise.ty() else {
                unreachable!("await operand was normalized to a native Promise")
            };
            // Awaiting for effect observes settlement and rejection only. The
            // checker may expose a large structural payload (for example
            // Bun's ShellOutput), but materializing or projecting that value
            // would be both unnecessary and observably wrong when the source
            // discards it. Preserve the Promise's owning payload ABI through
            // the suspension and let the expression statement drop it.
            return Ok(Expr::Await {
                value: Box::new(promise),
                r#type: *inner,
                loc: self.loc(node),
            });
        }
        let result = match promise.ty() {
            Type::Promise { inner }
                if (self.namespace_capsule(result) || dynamic_import)
                    && matches!(inner.as_ref(), Type::Record { .. }) =>
            {
                *inner
            }
            _ => result.clone(),
        };
        let compatible = match promise.ty() {
            Type::Promise { inner } => {
                *inner == result
                    || *inner == Type::Dyn
                    || result == Type::Dyn
                    || matches!(
                        (inner.as_ref(), &result),
                        (Type::Void, Type::Undefined) | (Type::Undefined, Type::Void)
                    )
                    || ir::record_views::view_pairs(&inner, &result, &self.records, &self.unions)
                        .is_some()
            }
            _ => false,
        };
        if !compatible {
            let source = self.contextual_type_description(&promise.ty());
            let target = self.contextual_type_description(&result);
            let Type::Promise { inner } = promise.ty() else {
                unreachable!("await operand was normalized to a native Promise")
            };
            let awaited = Expr::Await {
                value: Box::new(promise),
                r#type: (*inner).clone(),
                loc: self.loc(node),
            };
            return self.coerce(awaited, result.clone(), node).map_err(|_| {
                self.refuse(
                    node,
                    &format!(
                        "await requires a Promise matching the function result: {source} -> {target}"
                    ),
                )
            });
        }
        Ok(Expr::Await {
            value: Box::new(promise),
            r#type: result,
            loc: self.loc(node),
        })
    }
    pub(super) fn promise_type(&mut self, id: TypeId) -> Option<Type> {
        let symbol = self.checker.ty(id).symbol();
        let child_promise = symbol.0 != 0
            && self.checker.sym(symbol).name.as_ref() == "PromiseWithChild"
            && self.standard_child_symbol(symbol.0);
        if !child_promise
            && (symbol.0 == 0
                || self.checker.sym(symbol).name.as_ref() != "Promise"
                || !self.standard_promise(symbol))
        {
            return None;
        }
        let args = self.generic_arguments(id);
        if args.len() != 1 {
            return None;
        }
        let flags = self.checker.ty(args[0]).flags;
        let inner = if flags.intersects(TypeFlags::VOID | TypeFlags::NEVER | TypeFlags::UNDEFINED) {
            Type::Void
        } else if flags.intersects(TypeFlags::UNION)
            && self.checker.ty(args[0]).types().iter().any(|arm| {
                self.checker
                    .ty(*arm)
                    .flags
                    .intersects(TypeFlags::VOID | TypeFlags::NEVER | TypeFlags::UNDEFINED)
            })
        {
            // Promise<T | void> has one identity-bearing Promise handle, but
            // its fulfilled payload may be either T or JavaScript undefined.
            // Bare unit arms do not occupy typed IR slots, so retain that
            // payload in NativeValue instead of misclassifying Promise as a
            // structural record with then/catch/finally fields.
            Type::Dyn
        } else if flags.intersects(TypeFlags::NULL) {
            // Unit payloads have native tags, without a bare-unit callable ABI.
            Type::Dyn
        } else {
            self.type_id(args[0]).unwrap_or(Type::Dyn)
        };
        Some(Type::Promise {
            inner: Box::new(inner),
        })
    }
    fn native_thenable(&self, ty: &Type) -> bool {
        match ty {
            Type::Func { .. } | Type::Dyn => true,
            Type::Record { shape_id } => self.callables.contains_key(shape_id),
            Type::Union { union_id } => self.unions[*union_id]
                .arms
                .iter()
                .any(|a| self.native_thenable(a)),
            _ => false,
        }
    }
    fn refuse_namespace_thenable(&self, ty: &Type) -> Result<(), String> {
        if !self.namespace_values.non_thenable.contains(ty)
            && (self.namespace_capsule(ty)
                || matches!(ty, Type::Union { union_id } if self.unions[*union_id].arms.iter().any(|arm| self.namespace_capsule(arm))))
        {
            return Err(format!(
                "JSRN1001: {}:0..0: module namespace thenable assimilation requires a native namespace descriptor contract; native subset only, no fallback",
                self.file
            ));
        }
        Ok(())
    }
    pub(super) fn refuse_thenable(&self, ty: &Type, _node: Node) -> Result<(), String> {
        let refusal = |detail: &str| {
            format!(
                "JSRN1001: {}:0..0: {detail}; native subset only, no fallback",
                self.file
            )
        };
        if self.namespace_values.non_thenable.contains(ty) {
            return Ok(());
        }
        self.refuse_namespace_thenable(ty)?;
        if let Type::Record { shape_id } = ty
            && self.records[*shape_id]
                .fields
                .iter()
                .any(|f| f.name == "then" && self.native_thenable(&f.r#type))
        {
            return Err(refusal("native thenable assimilation is not ported"));
        }
        Ok(())
    }
    pub(super) fn standard_promise(&self, symbol: SymbolId) -> bool {
        self.checker.sym(symbol).declarations.iter().any(|n| {
            if n.is_nil() {
                return false;
            }
            let info = source_file_info(get_source_file_of_node(*n));
            let path = &info.file_name;
            path.ends_with("/lib.es5.d.ts") || path.ends_with("/lib.es2015.promise.d.ts")
        })
    }
    pub(super) fn promise_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        self.promise_call_expected(node, None)
    }
    pub(super) fn promise_call_expected(
        &mut self,
        node: Node,
        expected: Option<Type>,
    ) -> Result<Option<Expr>, String> {
        if node.is_nil() || node.kind() != SyntaxKind::CallExpression {
            return Ok(None);
        }
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let receiver = member.expression();
        let symbol = self.symbol(receiver);
        if symbol != 0
            && self.checker.sym(SymbolId(symbol)).name.as_ref() == "Promise"
            && self.standard_promise(SymbolId(symbol))
        {
            if member.name().text() == "race" {
                let args = node.arguments().into_iter().collect::<Vec<_>>();
                let [sequence] = args.as_slice() else {
                    return Err(self.refuse(node, "Promise.race requires one iterable"));
                };
                if sequence.kind() != SyntaxKind::ArrayLiteralExpression
                    || sequence
                        .elements()
                        .into_iter()
                        .any(|element| element.kind() == SyntaxKind::SpreadElement)
                {
                    // `Promise.race(pending.values())` (Recker's HLS downloader):
                    // drain the iterable and race Promise.resolve of each entry.
                    let value = self.expression(*sequence)?;
                    if std::env::var_os("JS_RUST_TRACE_PROMISE_RACE").is_some() {
                        eprintln!("js-rust: Promise.race iterable {:?}", value.ty());
                    }
                    let dyn_array = Type::Array {
                        elem: Box::new(Type::Dyn),
                    };
                    let entries = match value.ty() {
                        // Statically known containers convert without the
                        // dynamic iteration protocol.
                        Type::Array { .. } => {
                            let boxed = self.coerce(value, Type::Dyn, *sequence)?;
                            self.coerce(boxed, dyn_array.clone(), *sequence)?
                        }
                        Type::Set { elem } => {
                            let array = Expr::SetIntrinsic {
                                method: "toArray".into(),
                                receiver: Box::new(value),
                                args: vec![],
                                r#type: Type::Array { elem },
                                loc: self.loc(*sequence),
                            };
                            let boxed = self.coerce(array, Type::Dyn, *sequence)?;
                            self.coerce(boxed, dyn_array.clone(), *sequence)?
                        }
                        _ => {
                            let value = self.coerce(value, Type::Dyn, *sequence)?;
                            Expr::LibCall {
                                r#fn: "dyn.iterableToArray".into(),
                                args: vec![value],
                                r#type: dyn_array.clone(),
                                loc: self.loc(*sequence),
                            }
                        }
                    };
                    let raced = Expr::Intrinsic {
                        name: "promise.raceValues".into(),
                        args: vec![entries],
                        r#type: Type::Promise {
                            inner: Box::new(Type::Dyn),
                        },
                        loc: self.loc(node),
                    };
                    let target = expected.unwrap_or(self.ty(node)?);
                    return Ok(Some(
                        if matches!(target, Type::Promise { ref inner } if **inner == Type::Dyn) {
                            raced
                        } else {
                            self.coerce(raced, target, node)?
                        },
                    ));
                }
                let inferred = expected.unwrap_or(self.ty(node)?);
                let result = if matches!(inferred, Type::Promise { .. }) {
                    inferred
                } else {
                    // A generic `Promise.race<T>` may erase T at a reachable
                    // native specialization (and the generic object may look
                    // record-shaped to the structural checker). The promise
                    // itself is still an owning native handle; only its
                    // payload view is dynamic.
                    Type::Promise {
                        inner: Box::new(Type::Dyn),
                    }
                };
                let mut values = Vec::new();
                let mut mixed = false;
                for element in sequence.elements() {
                    let value = self.expression(element)?;
                    if !matches!(value.ty(), Type::Promise { .. }) {
                        if !parameter_abi::is_javascript(node) {
                            return Err(self.refuse(
                                element,
                                "Promise.race entries need native Promise storage",
                            ));
                        }
                        mixed = true;
                    }
                    values.push(value);
                }
                if mixed {
                    // Each entry goes through Promise.resolve, whether it is a
                    // plain value, an erased promise or a typed promise.
                    let elems = values
                        .into_iter()
                        .zip(sequence.elements())
                        .map(|(value, site)| self.coerce(value, Type::Dyn, site))
                        .collect::<Result<Vec<_>, _>>()?;
                    let raced = Expr::Intrinsic {
                        name: "promise.raceValues".into(),
                        args: vec![Expr::ArrayLit {
                            elems,
                            r#type: Type::Array {
                                elem: Box::new(Type::Dyn),
                            },
                            loc: self.loc(*sequence),
                        }],
                        r#type: Type::Promise {
                            inner: Box::new(Type::Dyn),
                        },
                        loc: self.loc(node),
                    };
                    return self.coerce(raced, result, node).map(Some);
                }
                return Ok(Some(Expr::Intrinsic {
                    name: "promise.raceArray".into(),
                    args: values,
                    r#type: result,
                    loc: self.loc(node),
                }));
            }
            if member.name().text() == "all" {
                let args = node.arguments().into_iter().collect::<Vec<_>>();
                let [sequence] = args.as_slice() else {
                    return Err(self.refuse(node, "Promise.all requires one tuple literal"));
                };
                let spread = sequence.kind() == SyntaxKind::ArrayLiteralExpression
                    && sequence
                        .elements()
                        .into_iter()
                        .any(|element| element.kind() == SyntaxKind::SpreadElement);
                if sequence.kind() != SyntaxKind::ArrayLiteralExpression || spread {
                    let requested = expected.unwrap_or(self.ty(node)?);
                    let result = if matches!(&requested, Type::Promise { inner } if matches!(inner.as_ref(), Type::Array { .. }))
                    {
                        requested.clone()
                    } else {
                        // Unchecked JavaScript commonly accumulates an empty
                        // array with push() before Promise.all. The checker can
                        // expose a tuple/record-like or erased result even
                        // though the runtime contract is still a homogeneous
                        // owning array of resolved values.
                        Type::Promise {
                            inner: Box::new(Type::Array {
                                elem: Box::new(Type::Dyn),
                            }),
                        }
                    };
                    let Type::Promise { inner } = &result else {
                        unreachable!()
                    };
                    let Type::Array { elem: result_elem } = inner.as_ref() else {
                        unreachable!()
                    };
                    // `[...running, last]`: spread entries decide the length.
                    let homogeneous = |ty: &Type| matches!(ty, Type::Array { elem } if matches!(elem.as_ref(), Type::Promise { .. }));
                    let values = if spread && !self.ty(*sequence).is_ok_and(|ty| homogeneous(&ty)) {
                        self.expected_expression(
                            *sequence,
                            Type::Array {
                                elem: Box::new(Type::Dyn),
                            },
                        )?
                    } else {
                        self.expression(*sequence)?
                    };
                    // `Promise.all(list.map(fn))` over an erased receiver
                    // (grpc-js's bindManyPorts): Promise.all accepts any
                    // iterable, so drain the dynamic value by the iteration
                    // protocol into owned entries.
                    let values = if values.ty() == Type::Dyn {
                        Expr::LibCall {
                            r#fn: "dyn.iterableToArray".into(),
                            args: vec![values],
                            r#type: Type::Array {
                                elem: Box::new(Type::Dyn),
                            },
                            loc: self.loc(*sequence),
                        }
                    } else {
                        values
                    };
                    let Type::Array { elem } = values.ty() else {
                        return Err(self.refuse(
                            *sequence,
                            "dynamic Promise.all input needs a native promise array",
                        ));
                    };
                    let settles_alike = |source: &Type| {
                        source == result_elem.as_ref()
                            || result_elem.as_ref() == &Type::Dyn
                            || matches!(
                                (source, result_elem.as_ref()),
                                (Type::Void, Type::Undefined) | (Type::Undefined, Type::Void)
                            )
                    };
                    // The checker can expect other results of JavaScript than
                    // its promises carry: settle the entries as values.
                    let differs =
                        matches!(elem.as_ref(), Type::Promise { inner } if !settles_alike(inner));
                    let (values, elem) = if differs && parameter_abi::is_javascript(node) {
                        let values = Expr::LibCall {
                            r#fn: "dyn.iterableToArray".into(),
                            args: vec![self.coerce(values, Type::Dyn, *sequence)?],
                            r#type: Type::Array {
                                elem: Box::new(Type::Dyn),
                            },
                            loc: self.loc(*sequence),
                        };
                        (values, Box::new(Type::Dyn))
                    } else {
                        (values, elem)
                    };
                    let Type::Promise { inner: source_elem } = elem.as_ref() else {
                        // Promise.all applies Promise.resolve to every iterable
                        // entry. A dynamically accumulated array may therefore
                        // mix plain payloads and native Promise handles; retain
                        // each owning value and perform that resolution in the
                        // Rust runtime.
                        let combined = Expr::Intrinsic {
                            name: "promise.allValuesInput".into(),
                            args: vec![values],
                            r#type: result.clone(),
                            loc: self.loc(node),
                        };
                        return Ok(Some(if result == requested {
                            combined
                        } else {
                            self.coerce(combined, requested, node)?
                        }));
                    };
                    if !settles_alike(source_elem) {
                        return Err(self.refuse(
                            node,
                            "dynamic Promise.all input/result element layouts differ",
                        ));
                    }
                    let combined = Expr::Intrinsic {
                        name: "promise.allInput".into(),
                        args: vec![values],
                        r#type: result.clone(),
                        loc: self.loc(node),
                    };
                    return Ok(Some(if result == requested {
                        combined
                    } else {
                        self.coerce(combined, requested, node)?
                    }));
                }
                let result = expected.unwrap_or(self.ty(node)?);
                if result == Type::Dyn {
                    // `return Promise.all([a.close(), !closed && b.close()])`
                    // from an erased JavaScript method (undici's
                    // EnvHttpProxyAgent): entries mix promises and plain
                    // values, so each owned entry is resolved by the runtime
                    // (Promise.resolve semantics) into the results array.
                    let array = Type::Array {
                        elem: Box::new(Type::Dyn),
                    };
                    let mut elems = Vec::new();
                    for element in sequence.elements() {
                        let value = self.expression(element)?;
                        elems.push(self.coerce(value, Type::Dyn, element)?);
                    }
                    let combined = Expr::Intrinsic {
                        name: "promise.allValuesInput".into(),
                        args: vec![Expr::ArrayLit {
                            elems,
                            r#type: array.clone(),
                            loc: self.loc(*sequence),
                        }],
                        r#type: Type::Promise {
                            inner: Box::new(array),
                        },
                        loc: self.loc(node),
                    };
                    return Ok(Some(self.coerce(combined, Type::Dyn, node)?));
                }
                let Type::Promise { inner } = &result else {
                    return Err(self.refuse(node, "Promise.all needs a native Promise result"));
                };
                if inner.as_ref() == &Type::Dyn {
                    let values = sequence
                        .elements()
                        .into_iter()
                        .map(|element| {
                            // `!closed && agent.close()` (undici): a logical or
                            // conditional entry yields either outcome, so box
                            // both and let Promise.resolve adopt a promise.
                            let source = primitives::primitive_source(element);
                            let either = source.kind() == SyntaxKind::ConditionalExpression
                                || (source.kind() == SyntaxKind::BinaryExpression
                                    && matches!(
                                        source.operator_token().kind(),
                                        SyntaxKind::AmpersandAmpersandToken
                                            | SyntaxKind::BarBarToken
                                            | SyntaxKind::QuestionQuestionToken
                                    ));
                            let value = if either {
                                self.expected_expression(element, Type::Dyn)?
                            } else {
                                self.expression(element)?
                            };
                            if matches!(value.ty(), Type::Promise { .. }) {
                                return Ok::<Expr, String>(value);
                            }
                            let value = self.coerce(value, Type::Dyn, element)?;
                            Ok::<Expr, String>(Expr::Intrinsic {
                                name: "promise.resolve".into(),
                                args: vec![value],
                                r#type: Type::Promise {
                                    inner: Box::new(Type::Dyn),
                                },
                                loc: self.loc(element),
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(Some(Expr::Intrinsic {
                        name: "promise.allDiscard".into(),
                        args: values,
                        r#type: result,
                        loc: self.loc(node),
                    }));
                }
                if let Type::Array { elem } = inner.as_ref() {
                    let values = sequence
                        .elements()
                        .into_iter()
                        .map(|element| {
                            let expected = Type::Promise {
                                inner: elem.clone(),
                            };
                            if let Some(resolved) =
                                self.promise_all_either_entry(element, &expected)?
                            {
                                return Ok(resolved);
                            }
                            self.expected_expression(element, expected)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(Some(Expr::Intrinsic {
                        name: "promise.allArray".into(),
                        args: values,
                        r#type: result,
                        loc: self.loc(node),
                    }));
                }
                let Type::Record { shape_id } = inner.as_ref() else {
                    return Err(self.refuse(
                        node,
                        "heterogeneous Promise.all result needs a fixed native tuple",
                    ));
                };
                let tuple = self.records[*shape_id].clone();
                if !tuple.tuple {
                    return Err(self.refuse(
                        node,
                        "heterogeneous Promise.all result is not a native tuple",
                    ));
                }
                let elements = sequence.elements().into_iter().collect::<Vec<_>>();
                if elements.len() != tuple.declared_order.len() {
                    return Err(
                        self.refuse(*sequence, "Promise.all input/result tuple lengths differ")
                    );
                }
                let values = elements
                    .into_iter()
                    .zip(&tuple.declared_order)
                    .map(|(element, name)| {
                        let field = tuple
                            .fields
                            .iter()
                            .find(|field| &field.name == name)
                            .expect("tuple declared field");
                        let expected = Type::Promise {
                            inner: Box::new(field.r#type.clone()),
                        };
                        if let Some(resolved) = self.promise_all_either_entry(element, &expected)? {
                            return Ok(resolved);
                        }
                        // A contextual element can still lower to a Promise of
                        // another representation; the tuple slot needs exactly
                        // this one.
                        let value = self.expected_expression(element, expected.clone())?;
                        self.coerce(value, expected, element)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                return Ok(Some(Expr::Intrinsic {
                    name: "promise.allTuple".into(),
                    args: values,
                    r#type: result,
                    loc: self.loc(node),
                }));
            }
            if member.name().text() == "reject" {
                let args = node.arguments().into_iter().collect::<Vec<_>>();
                if args.len() > 1 {
                    return Err(self.refuse(node, "Promise.reject extra arguments are not ported"));
                }
                let requested = expected.unwrap_or(self.ty(node)?);
                // `Promise.reject(error).then(...)` (Recker's HlsPromise.then):
                // with no Promise expectation the rejected promise is an owning
                // handle with a Dyn payload, viewed as the requested type.
                let (result, view) = match requested {
                    Type::Promise { .. } => (requested, None),
                    other => (
                        Type::Promise {
                            inner: Box::new(Type::Dyn),
                        },
                        Some(other),
                    ),
                };
                let value = if let Some(reason) = args.first() {
                    let value = self.expression(*reason)?;
                    self.coerce(value, Type::Dyn, *reason)?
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
                let rejected = Expr::Intrinsic {
                    name: "promise.reject".into(),
                    args: vec![value],
                    r#type: result,
                    loc: self.loc(node),
                };
                return Ok(Some(match view {
                    Some(view) => self.coerce(rejected, view, node)?,
                    None => rejected,
                }));
            }
            if member.name().text() == "allSettled" {
                // grpc-js's DNS resolver and Recker's MCP tools.
                let args = node.arguments().into_iter().collect::<Vec<_>>();
                let [iterable] = args.as_slice() else {
                    return Err(self.refuse(node, "Promise.allSettled requires one iterable"));
                };
                self.ensure_exception_classes(node)?;
                let array = Type::Array {
                    elem: Box::new(Type::Dyn),
                };
                let source = primitives::primitive_source(*iterable);
                let values = if source.kind() == SyntaxKind::ArrayLiteralExpression
                    && source.elements().into_iter().all(|element| {
                        !matches!(
                            element.kind(),
                            SyntaxKind::SpreadElement | SyntaxKind::OmittedExpression
                        )
                    }) {
                    let mut elems = Vec::new();
                    for element in source.elements() {
                        let value = self.expression(element)?;
                        elems.push(self.coerce(value, Type::Dyn, element)?);
                    }
                    Expr::ArrayLit {
                        elems,
                        r#type: array.clone(),
                        loc: self.loc(*iterable),
                    }
                } else {
                    let value = self.expression(*iterable)?;
                    let value = self.coerce(value, Type::Dyn, *iterable)?;
                    self.coerce(value, array.clone(), *iterable)?
                };
                let result = Type::Promise {
                    inner: Box::new(Type::Dyn),
                };
                let settled = Expr::Intrinsic {
                    name: "promise.allSettled".into(),
                    args: vec![values],
                    r#type: result.clone(),
                    loc: self.loc(node),
                };
                return Ok(Some(match expected {
                    Some(target) if target != result => {
                        self.coerce(settled, target.clone(), node)?
                    }
                    _ => settled,
                }));
            }
            if member.name().text() != "resolve" {
                return Err(self.refuse(node, "Promise static method is not ported"));
            }
            let args = node.arguments().into_iter().collect::<Vec<_>>();
            if args.len() > 1 {
                return Err(self.refuse(node, "Promise.resolve extra arguments are not ported"));
            }
            let contextual = expected.is_some();
            let mut result = match expected {
                Some(ty) => ty,
                None => self.ty(node)?,
            };
            if !contextual && !matches!(result, Type::Promise { .. }) {
                let id = self.checker.get_type_at_location(node);
                let symbol = self.checker.ty(id).symbol();
                if symbol.0 != 0
                    && self.checker.sym(symbol).name.as_ref() == "Promise"
                    && self.standard_promise(symbol)
                    && self.generic_arguments(id).len() == 1
                {
                    // A checker-known Promise may have a payload whose class
                    // layout cannot be named at this call site. Keep its
                    // owning Promise identity and check the payload at use.
                    result = Type::Promise {
                        inner: Box::new(Type::Dyn),
                    };
                }
            }
            if !matches!(result, Type::Promise { .. }) {
                return Err(self.refuse(node, "Promise.resolve needs a native Promise contract"));
            }
            let Type::Promise { inner: payload } = &result else {
                unreachable!()
            };
            let mut values = args
                .into_iter()
                .map(|arg| {
                    let source = self.ty(arg)?;
                    self.refuse_thenable(&source, arg)?;
                    // A callback may return T or Promise<T>. Contextualizing
                    // its call as T projects the union before Promise.resolve
                    // gets a chance to adopt a live promise.
                    if let Type::Union { union_id } = &source
                        && self.unions[*union_id]
                            .arms
                            .iter()
                            .any(|arm| matches!(arm, Type::Promise { .. }))
                    {
                        let value = self.expression(arg)?;
                        return self.coerce(value, Type::Dyn, arg);
                    }
                    if contextual
                        && !matches!(**payload, Type::Void | Type::Undefined)
                        && !matches!(source, Type::Promise { .. } | Type::Null | Type::Undefined)
                    {
                        self.expected_expression(arg, (**payload).clone())
                    } else {
                        self.expression(arg)
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            if values
                .first()
                .is_some_and(|value| matches!(value.ty(), Type::Promise { .. }))
            {
                return self.coerce(values.remove(0), result, node).map(Some);
            }
            if values
                .first()
                .is_some_and(|value| matches!(value.ty(), Type::Null | Type::Undefined))
            {
                let value = values.remove(0);
                values.push(self.coerce(value, Type::Dyn, node)?);
            }
            if let Some(value) = values.first() {
                self.refuse_thenable(&value.ty(), node)?;
            }
            let inner = values.first().map(Expr::ty).unwrap_or(Type::Void);
            let ty = Type::Promise {
                inner: Box::new(inner),
            };
            let value = Expr::Intrinsic {
                name: "promise.resolve".into(),
                args: values,
                r#type: ty,
                loc: self.loc(node),
            };
            return self.coerce(value, result, node).map(Some);
        }
        // `import(target).then(module => module.create())` (raffel's fs-routes
        // loader) where the target is outside the native subset: the import
        // always rejects with JSR1031, so the fulfillment callback never runs
        // and is not lowered (its module is never compiled). The chained
        // promise rejects with the same error.
        let import_call = receivers::reference_node(receiver);
        if member.name().text() == "then"
            && import_call.kind() == SyntaxKind::CallExpression
            && import_call.expression().kind() == SyntaxKind::ImportKeyword
            && self
                .unported_lazy_imports
                .contains(&declarations::Key::of(import_call))
        {
            if node.arguments().len() != 1 {
                return Err(self.refuse(
                    node,
                    "then with a rejection handler on an import outside the native subset is not ported",
                ));
            }
            let specifier = import_call
                .arguments()
                .into_iter()
                .next()
                .map(|specifier| specifier.text().to_string())
                .unwrap_or_default();
            let r#type = match expected {
                Some(ty @ Type::Promise { .. }) => ty,
                _ => match self.ty(node) {
                    Ok(ty @ Type::Promise { .. }) => ty,
                    _ => Type::Promise {
                        inner: Box::new(Type::Dyn),
                    },
                },
            };
            return Ok(Some(Expr::Intrinsic {
                name: "module.import.unported".into(),
                args: vec![Expr::StrLit {
                    value: specifier,
                    r#type: Type::String,
                    loc: self.loc(import_call),
                }],
                r#type,
                loc: self.loc(node),
            }));
        }
        let checked_receiver = self.ty(receiver).ok();
        let method = member.name().text();
        let promise_method = matches!(method, "then" | "catch" | "finally");
        let represented_promise = matches!(checked_receiver, Some(Type::Promise { .. }))
            || promise_method && matches!(checked_receiver, Some(Type::Dyn)) && {
                // JavaScript declarations often expose a fluent result as
                // `any` even when lowering the call proves an owning
                // Promise. Probe on an isolated graph, then lower the real
                // receiver exactly once below.
                let mut probe = self.diagnostic_fork();
                probe
                    .expression(receiver)
                    .is_ok_and(|value| matches!(value.ty(), Type::Promise { .. }))
            };
        if !represented_promise {
            return Ok(None);
        }
        if !promise_method {
            return Err(self.refuse(node, "Promise method is not ported"));
        }
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        let max_args = if matches!(method, "catch" | "finally") {
            1
        } else {
            2
        };
        if args.len() > max_args {
            return Err(self.refuse(
                node,
                &format!("Promise.{method} extra arguments are not ported"),
            ));
        }
        if matches!(method, "catch" | "finally") || args.len() == 2 {
            self.ensure_exception_classes(node)?;
        }
        let native_fetch = self.ambient_fetch_call(receiver);
        let recv = self.expression(receiver)?;
        // A captured slot can still store Promise<T> | undefined after
        // the checker narrowed the receiver. Keep the checked union tag
        // projection before erasing the promise to its runtime handle.
        let recv = if let (Type::Union { .. }, Some(checked @ Type::Promise { .. })) =
            (recv.ty(), checked_receiver.as_ref())
        {
            self.coerce(recv, checked.clone(), receiver)?
        } else {
            recv
        };
        let source_inner = if native_fetch {
            // Response is an identity-bearing host handle. A declaration
            // projection collected in the checked graph must never turn its
            // Promise payload into a structural record in the execution graph.
            // Every Response property is selected dynamically from the same
            // NativeValue::HttpResponse identity.
            Box::new(Type::Dyn)
        } else {
            match recv.ty() {
                Type::Promise { inner } => inner,
                // Some host promises intentionally remain erased while their
                // recursive payload is projected only after await (notably
                // fetch/Response). The checker still proves the receiver's
                // Promise contract, and Dyn owns the same NativeValue::Promise.
                Type::Dyn => match checked_receiver.as_ref() {
                    Some(Type::Promise { inner }) => inner.clone(),
                    _ => {
                        return Err(
                            self.refuse(receiver, "Promise receiver has no owning native contract")
                        );
                    }
                },
                other => {
                    return Err(self.refuse(
                        receiver,
                        &format!(
                            "Promise receiver has no owning native contract: storage={other:?}, checked={checked_receiver:?}"
                        ),
                    ));
                }
            }
        };
        let recv = self.coerce(recv, Type::Dyn, receiver)?;
        if method == "finally" {
            let callback = if let Some(arg) = args.first().copied() {
                if matches!(
                    arg.kind(),
                    SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
                ) {
                    let id = self.checker.get_type_at_location(arg);
                    let signatures = self.checker.get_signatures_of_type(id, SignatureKind::CALL);
                    if signatures.len() != 1 {
                        return Err(self.refuse(arg, "Promise finally signature is not ported"));
                    }
                    let result = self.checker.get_return_type_of_signature(signatures[0]);
                    let result = if self
                        .checker
                        .ty(result)
                        .flags
                        .intersects(TypeFlags::VOID | TypeFlags::NEVER)
                    {
                        Type::Void
                    } else {
                        self.type_id(result).unwrap_or(Type::Dyn)
                    };
                    let callback = self.closure(
                        arg,
                        Some(Type::Func {
                            rest: false,
                            params: vec![],
                            ret: Box::new(result),
                        }),
                    )?;
                    self.coerce(callback, Type::Dyn, arg)?
                } else {
                    self.expected_expression(arg, Type::Dyn)?
                }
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
            let target = Type::Promise {
                inner: source_inner,
            };
            let value = Expr::DynInvoke {
                recv: Box::new(recv),
                method: "finally".into(),
                callee_name: "Promise.finally".into(),
                optional: false,
                args: vec![callback],
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            let value = self.coerce(value, target, node)?;
            return if let Some(expected) = expected {
                self.coerce(value, expected, node).map(Some)
            } else {
                Ok(Some(value))
            };
        }
        let mut values = Vec::new();
        let mut results = [None, None];
        // `catch(onRejected)` is exactly `then(undefined, onRejected)`.  Keep
        // one native reaction path so both forms have identical scheduling,
        // adoption and identity behavior.
        if method == "catch" {
            values.push(self.coerce(
                Expr::UnitLit {
                    unit: "undefined",
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                },
                Type::Dyn,
                node,
            )?);
        }
        for (argument_index, arg) in args.into_iter().enumerate() {
            let index = if method == "catch" { 1 } else { argument_index };
            // A Promise<void> callback still receives the JavaScript undefined value.
            if matches!(
                arg.kind(),
                SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
            ) {
                let id = self.checker.get_type_at_location(arg);
                let signatures = self.checker.get_signatures_of_type(id, SignatureKind::CALL);
                if signatures.len() != 1 {
                    return Err(self.refuse(arg, "Promise reaction signature is not ported"));
                }
                let ret = self.checker.get_return_type_of_signature(signatures[0]);
                let checked_ret = self.checker.ty(ret);
                let voidish = checked_ret
                    .flags
                    .intersects(TypeFlags::VOID | TypeFlags::NEVER)
                    || (checked_ret.flags.intersects(TypeFlags::UNION)
                        && checked_ret.types().iter().all(|arm| {
                            self.checker.ty(*arm).flags.intersects(
                                TypeFlags::VOID | TypeFlags::UNDEFINED | TypeFlags::NEVER,
                            )
                        }));
                let ret = if voidish {
                    // Optional calls naturally return void | undefined. Both
                    // arms carry JavaScript undefined, so a Promise reaction
                    // needs no synthetic union payload or dynamic fallback.
                    Type::Void
                } else {
                    let ty = self.type_id(ret).ok_or_else(|| {
                        self.refuse(arg, "Promise reaction result has no native representation")
                    })?;
                    if matches!(ty, Type::Null | Type::Undefined) {
                        Type::Dyn
                    } else {
                        ty
                    }
                };
                self.refuse_thenable(&ret, arg)?;
                let inner = source_inner.clone();
                let param =
                    if index == 1 || matches!(*inner, Type::Void | Type::Null | Type::Undefined) {
                        Type::Dyn
                    } else {
                        *inner
                    };
                if native_fetch
                    && index == 0
                    && let Some(parameter) = arg.parameters().into_iter().next()
                    && parameter.name().kind() == SyntaxKind::Identifier
                {
                    // The checked declaration graph may preserve structural
                    // Response views for individual member reads. The runtime
                    // parameter nevertheless owns one native Response handle;
                    // keep every use of that binding on its dynamic identity.
                    let symbol = self.symbol(parameter.name());
                    if symbol != 0 {
                        self.data_bindings.insert(symbol);
                    }
                }
                if index == 1
                    && let Some(parameter) = arg.parameters().into_iter().next()
                    && parameter.name().kind() == SyntaxKind::Identifier
                {
                    // A rejection reason is `any`: `(error: { code?: string })
                    // => ...` annotates an unchecked view of whatever was
                    // thrown (usually an Error instance), so the binding keeps
                    // the dynamic reason and reads its fields through it.
                    let symbol = self.symbol(parameter.name());
                    if symbol != 0 {
                        self.data_bindings.insert(symbol);
                    }
                }
                let callback = self.closure(
                    arg,
                    Some(Type::Func {
                        rest: false,
                        params: vec![param],
                        ret: Box::new(ret),
                    }),
                )?;
                results[index] = reaction_result(&callback.ty());
                values.push(self.coerce(callback, Type::Dyn, arg)?);
            } else {
                let value = self.expected_expression(arg, Type::Dyn)?;
                results[index] = match &value {
                    Expr::DynFrom { value, .. } => reaction_result(&value.ty()),
                    Expr::UnitLit { .. } => None,
                    _ if self.checker_any(arg) => Some(Type::Dyn),
                    _ => None,
                };
                values.push(value);
            }
        }
        let mut arms = vec![results[0].take().unwrap_or(*source_inner)];
        if let Some(rejected) = results[1].take() {
            arms.push(rejected);
        }
        let mut normalized = Vec::new();
        for arm in arms {
            match arm {
                Type::Void => normalized.push(Type::Undefined),
                Type::Union { union_id } => normalized.extend(self.unions[union_id].arms.clone()),
                arm => normalized.push(arm),
            }
        }
        let inner = self
            .intern_union(normalized)
            .ok_or_else(|| self.refuse(node, "Promise reaction result union is not ported"))?;
        let target = Type::Promise {
            inner: Box::new(if inner == Type::Undefined {
                Type::Void
            } else {
                inner
            }),
        };
        let value = Expr::DynInvoke {
            recv: Box::new(recv),
            method: "then".into(),
            callee_name: format!("Promise.{method}"),
            optional: false,
            args: values,
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        let value = self.coerce(value, target, node)?;
        // The checker may contextually discard a reaction result, producing
        // Promise<void>, even though the concrete callback returns a value
        // (notably a bound JavaScript callback with an erased result).  Keep
        // the same promise identity and install the requested payload view;
        // coercing through Dyn is the standard zero-copy Promise view bridge.
        let value = if let Some(expected) = expected {
            self.coerce(value, expected, node)?
        } else {
            value
        };
        Ok(Some(value))
    }
}

fn reaction_result(ty: &Type) -> Option<Type> {
    let Type::Func { ret, .. } = ty else {
        return None;
    };
    Some(match ret.as_ref() {
        Type::Promise { inner } => (**inner).clone(),
        ret => ret.clone(),
    })
}
