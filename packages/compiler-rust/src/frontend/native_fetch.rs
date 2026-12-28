//! Fetch objects keep their native brand and identity behind NativeValue.
use super::*;
use source_frontend::prelude::get_source_file_of_node;

impl Lowerer<'_> {
    pub(super) fn readable_stream_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        if callee.kind() != SyntaxKind::Identifier || callee.text() != "ReadableStream" {
            return Ok(None);
        }
        let symbol = self.symbol(callee);
        if self.standard_name(symbol, &["ReadableStream"]).is_none()
            && !(parameter_abi::is_javascript(node) && self.ambient_reference(symbol))
        {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if arguments.len() > 2
            || arguments
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Err(self.refuse(node, "ReadableStream needs a source and optional strategy"));
        }
        let mut limit = None;
        if let Some(strategy) = arguments.get(1) {
            // A direct count strategy has no getter or custom size algorithm.
            // Leave computed strategies and byte-length queues unsupported.
            let valid_source = arguments[0].kind() == SyntaxKind::ObjectLiteralExpression;
            if valid_source && strategy.kind() == SyntaxKind::ObjectLiteralExpression {
                let properties = strategy.properties().into_iter().collect::<Vec<_>>();
                if let [property] = properties.as_slice()
                    && property.kind() == SyntaxKind::PropertyAssignment
                    && property.name().kind() == SyntaxKind::Identifier
                    && property.name().text() == "highWaterMark"
                    && property.initializer().kind() == SyntaxKind::NumericLiteral
                    && property
                        .initializer()
                        .text()
                        .parse::<f64>()
                        .is_ok_and(|n| n.is_finite() && n >= 0.0)
                {
                    limit = Some(property.initializer());
                }
            }
            if limit.is_none() {
                return Err(self.refuse(
                    *strategy,
                    "ReadableStream strategy requires a literal nonnegative highWaterMark",
                ));
            }
        }
        if let Some(source) = arguments.first()
            && source.kind() == SyntaxKind::ObjectLiteralExpression
        {
            for property in source.properties() {
                if property.kind() == SyntaxKind::PropertyAssignment
                    && property.name().kind() == SyntaxKind::Identifier
                    && property.name().text() == "type"
                {
                    if limit.is_some() {
                        return Err(self.refuse(
                            property,
                            "byte stream strategies require byte-length accounting",
                        ));
                    }
                    let value = primitives::primitive_source(property.initializer());
                    if value.kind() != SyntaxKind::StringLiteral || value.text() != "bytes" {
                        return Err(self.refuse(
                            property,
                            "ReadableStream underlying source type must be the literal 'bytes'",
                        ));
                    }
                    // The native stream already owns byte chunks. The standard
                    // byte-source discriminator therefore changes no storage;
                    // retaining it on the source object is sufficient for
                    // callback `this` reads while construction validates it.
                    continue;
                }
                if !matches!(
                    property.kind(),
                    SyntaxKind::MethodDeclaration
                        | SyntaxKind::PropertyAssignment
                        | SyntaxKind::ShorthandPropertyAssignment
                ) || property.name().kind() != SyntaxKind::Identifier
                    || !matches!(property.name().text(), "start" | "pull" | "cancel")
                {
                    return Err(self.refuse(
                        property,
                        "ReadableStream underlying sources support start, pull, cancel, and type: 'bytes'",
                    ));
                }
                let callback = match property.kind() {
                    SyntaxKind::MethodDeclaration => property,
                    SyntaxKind::ShorthandPropertyAssignment => {
                        // `{ pull }`: the callback is the named function.
                        let symbol = self.checker.get_shorthand_assignment_value_symbol(property);
                        let declaration =
                            (symbol.0 != 0).then(|| self.checker.sym(symbol).value_declaration);
                        match declaration {
                            Some(declaration) if declaration.is_nil() => continue,
                            Some(declaration)
                                if declaration.kind() == SyntaxKind::VariableDeclaration =>
                            {
                                declaration.initializer()
                            }
                            Some(declaration) => declaration,
                            None => continue,
                        }
                    }
                    _ => property.initializer(),
                };
                if callback.is_nil()
                    || !matches!(
                        callback.kind(),
                        SyntaxKind::ArrowFunction
                            | SyntaxKind::FunctionExpression
                            | SyntaxKind::FunctionDeclaration
                            | SyntaxKind::MethodDeclaration
                    )
                {
                    continue;
                }
                for parameter in receivers::parameters(callback) {
                    if parameter.name().kind() != SyntaxKind::Identifier {
                        continue;
                    }
                    let symbol = self.symbol(parameter.name());
                    if symbol != 0 {
                        self.data_bindings.insert(symbol);
                        self.data_types
                            .insert(self.checker.get_type_at_location(parameter));
                    }
                }
            }
        }
        let source = if let Some(source) = arguments.first() {
            self.expected_expression(*source, Type::Dyn)?
        } else {
            self.coerce(
                Expr::UnitLit {
                    unit: "undefined".into(),
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                },
                Type::Dyn,
                node,
            )?
        };
        let mut args = vec![source];
        if let Some(limit) = limit {
            args.push(self.expected_expression(limit, Type::F64)?);
        }
        Ok(Some(Expr::LibCall {
            r#fn: "web.readableStreamNew".into(),
            args,
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    pub(super) fn text_decoder_stream_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        if callee.kind() != SyntaxKind::Identifier || callee.text() != "TextDecoderStream" {
            return Ok(None);
        }
        let symbol = self.symbol(callee);
        if self.standard_name(symbol, &["TextDecoderStream"]).is_none() {
            return Ok(None);
        }
        if !node.arguments().is_empty() {
            return Err(self.refuse(
                node,
                "TextDecoderStream currently supports the default UTF-8 constructor",
            ));
        }
        Ok(Some(Expr::LibCall {
            r#fn: "web.textDecoderStreamNew".into(),
            args: vec![],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    pub(super) fn transform_stream_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        if callee.kind() != SyntaxKind::Identifier || callee.text() != "TransformStream" {
            return Ok(None);
        }
        let symbol = self.symbol(callee);
        if self.standard_name(symbol, &["TransformStream"]).is_none()
            && !self.ambient_reference(symbol)
        {
            return Ok(None);
        }
        let mut args = Vec::new();
        if !node.arguments().is_empty() {
            let source = node.arguments().get(0);
            if node.arguments().len() != 1 || source.kind() != SyntaxKind::ObjectLiteralExpression {
                return Err(self.refuse(
                    node,
                    "TransformStream requires a single transformer literal",
                ));
            }
            for property in source.properties() {
                if !matches!(
                    property.kind(),
                    SyntaxKind::MethodDeclaration | SyntaxKind::PropertyAssignment
                ) || property.name().kind() != SyntaxKind::Identifier
                    || !matches!(property.name().text(), "start" | "transform" | "flush")
                {
                    return Err(
                        self.refuse(property, "unsupported TransformStream transformer member")
                    );
                }
                let callback = if property.kind() == SyntaxKind::MethodDeclaration {
                    property
                } else {
                    property.initializer()
                };
                if !matches!(
                    callback.kind(),
                    SyntaxKind::MethodDeclaration
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::FunctionExpression
                ) {
                    return Err(self.refuse(
                        property,
                        "TransformStream callbacks require a function body",
                    ));
                }
                for parameter in receivers::parameters(callback) {
                    if parameter.name().kind() == SyntaxKind::Identifier {
                        let id = self.symbol(parameter.name());
                        if id != 0 {
                            self.data_bindings.insert(id);
                        }
                    }
                }
            }
            args.push(self.expected_expression(source, Type::Dyn)?);
        }
        Ok(Some(Expr::LibCall {
            r#fn: "web.transformStreamNew".into(),
            args,
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    /// Whether `new X(..)` names the global Fetch class. JavaScript without
    /// Node or DOM declarations leaves the name unresolved.
    fn ambient_fetch_constructor(&mut self, node: Node) -> bool {
        let symbol = self.symbol(node.expression());
        let result = self.checker.get_type_at_location(node);
        !self.bindings.contains_key(&symbol)
            && !self.module_bindings.contains_key(&symbol)
            && !self.outer.iter().any(|scope| scope.contains_key(&symbol))
            && (self.standard_fetch_value_type(result)
                || (symbol == 0 && parameter_abi::is_javascript(node)))
    }

    pub(super) fn headers_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::NewExpression
            || node.expression().kind() != SyntaxKind::Identifier
            || node.expression().text() != "Headers"
        {
            return Ok(None);
        }
        if !self.ambient_fetch_constructor(node) {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if arguments.len() > 1
            || arguments
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Err(self.refuse(node, "Headers construction accepts at most one initializer"));
        }
        let init = if let Some(init) = arguments.first() {
            self.expected_expression(*init, Type::Dyn)?
        } else {
            self.coerce(
                Expr::UnitLit {
                    unit: "undefined".into(),
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                },
                Type::Dyn,
                node,
            )?
        };
        Ok(Some(Expr::LibCall {
            r#fn: "fetch.headersNew".into(),
            args: vec![init],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    pub(super) fn abort_controller_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        if callee.kind() != SyntaxKind::Identifier || callee.text() != "AbortController" {
            return Ok(None);
        }
        if !self.ambient_fetch_constructor(node) {
            return Ok(None);
        }
        if !node.arguments().is_empty() {
            return Err(self.refuse(node, "AbortController constructor takes no arguments"));
        }
        // An abort without a reason creates a DOMException.
        self.ensure_exception_classes(node)?;
        Ok(Some(Expr::LibCall {
            r#fn: "abort.controllerNew".into(),
            args: vec![],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }
    pub(super) fn fetch_constructor(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::NewExpression
            || node.expression().kind() != SyntaxKind::Identifier
            || !matches!(node.expression().text(), "Request" | "Response")
        {
            return Ok(None);
        }
        let request = node.expression().text() == "Request";
        if !self.ambient_fetch_constructor(node) {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if (request && arguments.is_empty())
            || arguments.len() > 2
            || arguments
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Err(self.refuse(
                node,
                if request {
                    "Request construction requires an input and an optional init object"
                } else {
                    "Response construction accepts a body and an optional init object"
                },
            ));
        }
        let body = if let Some(body) = arguments.first() {
            self.expected_expression(*body, Type::Dyn)?
        } else {
            self.coerce(
                Expr::UnitLit {
                    unit: "undefined".into(),
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                },
                Type::Dyn,
                node,
            )?
        };
        let init = if let Some(init) = arguments.get(1) {
            self.expected_expression(*init, Type::Dyn)?
        } else {
            self.coerce(
                Expr::UnitLit {
                    unit: "undefined".into(),
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                },
                Type::Dyn,
                node,
            )?
        };
        Ok(Some(Expr::LibCall {
            r#fn: if request {
                "fetch.requestNew"
            } else {
                "fetch.responseNew"
            }
            .into(),
            args: vec![body, init],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    pub(super) fn ambient_fetch_call(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let target = node.expression();
        let binding = if target.kind() == SyntaxKind::Identifier && target.text() == "fetch" {
            target
        } else if target.kind() == SyntaxKind::PropertyAccessExpression
            && target.name().text() == "fetch"
            && target.expression().kind() == SyntaxKind::Identifier
            && target.expression().text() == "globalThis"
        {
            target.expression()
        } else {
            return false;
        };
        let symbol = self.symbol(binding);
        self.ambient_reference(symbol)
    }

    pub(super) fn standard_fetch_value_type(&self, id: TypeId) -> bool {
        let symbol = self.checker.ty(id).symbol();
        if symbol.0 == 0
            || !matches!(
                self.checker.sym(symbol).name.as_ref(),
                "Request"
                    | "Response"
                    | "Headers"
                    | "RequestInit"
                    | "AbortController"
                    | "AbortSignal"
            )
        {
            return false;
        }
        self.checker
            .sym(symbol)
            .declarations
            .iter()
            .any(|declaration| {
                if declaration.is_nil() {
                    return false;
                }
                let path = source_file_info(get_source_file_of_node(*declaration))
                    .file_name
                    .replace('\\', "/");
                crate::project::standard_lib_name(&path).is_some()
                    || path.contains("/node_modules/@types/node/web-globals/")
                    || path.contains("/node_modules/undici-types/")
                    || path.contains("/node_modules/bun-types/")
            })
    }

    pub(super) fn standard_headers_type(&self, id: TypeId) -> bool {
        let symbol = self.checker.ty(id).symbol();
        symbol.0 != 0
            && self.checker.sym(symbol).name.as_ref() == "Headers"
            && self.standard_fetch_value_type(id)
    }

    /// Resolving a package's JavaScript instead of its declaration can
    /// erase the type of Response.headers. Only restore the brand for a
    /// known fetch owner or an immutable binding to the awaited builtin.
    pub(super) fn fetch_headers_owner(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::PropertyAccessExpression || node.name().text() != "headers" {
            return false;
        }
        let owner = primitives::primitive_source(node.expression());
        let id = self.checker.get_type_at_location(owner);
        let symbol = self.checker.ty(id).symbol();
        if self.standard_fetch_value_type(id)
            && matches!(
                self.checker.sym(symbol).name.as_ref(),
                "Request" | "Response"
            )
        {
            return true;
        }
        let value = if owner.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(owner);
            if symbol == 0 {
                return false;
            }
            let decl = self
                .checker
                .sym(source_frontend::prelude::SymbolId(symbol))
                .value_declaration;
            if decl.is_nil()
                || decl.kind() != SyntaxKind::VariableDeclaration
                || !decl.parent().flags().intersects(NodeFlags::CONSTANT)
                || decl.initializer().is_nil()
            {
                return false;
            }
            primitives::primitive_source(decl.initializer())
        } else {
            owner
        };
        value.kind() == SyntaxKind::AwaitExpression
            && self.ambient_fetch_call(primitives::primitive_source(value.expression()))
    }
}
