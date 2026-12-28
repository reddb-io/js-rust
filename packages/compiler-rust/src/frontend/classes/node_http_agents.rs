//! `node:http` / `node:https` Agent constructor identities for dependency-owned
//! subclasses (ssh2's SSHTTPAgent/SSHTTPSAgent). `https.Agent` extends
//! `http.Agent` and that one `EventEmitter`, exactly as in Node, so
//! `instanceof` follows the same chain. An Agent carries its options and
//! limits, which `http.request({ agent })` reads. Native requests open their
//! own connections, so the methods that move sockets through the pool are
//! refused at runtime.
use super::*;

pub(super) const HTTP: &str = "native_builtin_HttpAgent";
pub(super) const HTTPS: &str = "native_builtin_HttpsAgent";

/// Every Agent method takes its declared arguments as up to three values.
const METHOD_ARGUMENTS: usize = 3;

/// The properties the constructor assigns, which can run subclass setters.
const ASSIGNED: [&str; 15] = [
    "options",
    "defaultPort",
    "protocol",
    "requests",
    "sockets",
    "freeSockets",
    "keepAliveMsecs",
    "keepAlive",
    "maxSockets",
    "maxFreeSockets",
    "scheduling",
    "maxTotalSockets",
    "totalSocketCount",
    "agentKeepAliveTimeoutBuffer",
    "maxCachedSessions",
];

pub(super) fn is_agent(class: &str) -> bool {
    matches!(class, HTTP | HTTPS)
}

fn agent_methods(class: &str) -> &'static [&'static str] {
    match class {
        HTTP => &[
            "createConnection",
            "getName",
            "addRequest",
            "createSocket",
            "removeSocket",
            "keepSocketAlive",
            "reuseSocket",
            "destroy",
        ],
        HTTPS => &[
            "createConnection",
            "getName",
            "_getSession",
            "_cacheSession",
            "_evictSession",
        ],
        _ => &[],
    }
}

impl ClassGraph {
    /// Whether an instance carries state that a native constructor assigned.
    pub(in crate::frontend) fn native_heritage(&self, class: &str) -> bool {
        self.subclass(class, HTTP) || self.stream_base(class).is_some()
    }

    /// The setters that the native Agent constructor can reach.
    pub(in crate::frontend) fn collect_agent_setters(
        &self,
        setters: &mut std::collections::BTreeMap<(usize, String), Node>,
    ) {
        for (index, definition) in self.definitions.iter().enumerate() {
            if !definition.node.is_nil() && self.subclass(&definition.name, HTTP) {
                self.collect_setters(index, setters);
            }
        }
    }
}

impl Lowerer<'_> {
    /// `this` and the constructor's options.
    pub(super) fn agent_constructor(&mut self, index: usize, function: &mut Function) {
        let secure = self.classes.definitions[index].name == HTTPS;
        for name in ASSIGNED {
            self.classes.dynamic_writes.insert(name.to_owned());
        }
        let read = |slot: usize| Expr::VarRef {
            local_id: format!("p{slot}"),
            r#type: function.params[slot].r#type.clone(),
            loc: function.loc.clone(),
        };
        let expr = Expr::LibCall {
            r#fn: if secure {
                "https.agentInit"
            } else {
                "http.agentInit"
            }
            .into(),
            args: vec![
                Expr::DynFrom {
                    value: Box::new(read(0)),
                    r#type: Type::Dyn,
                    loc: function.loc.clone(),
                },
                read(1),
            ],
            r#type: Type::Void,
            loc: function.loc.clone(),
        };
        function.body.push(Stmt::Expression {
            expr,
            loc: function.loc.clone(),
        });
    }

    /// The prototype methods of an Agent class, as functions that subclasses
    /// inherit, override and reach through `super`.
    pub(in crate::frontend) fn agent_method_functions(&mut self, index: usize) -> Vec<Function> {
        let class = self.classes.definitions[index].name.clone();
        let names = agent_methods(&class);
        if names.is_empty() {
            return Vec::new();
        }
        let loc = self.classes.layouts[index].as_ref().unwrap().loc.clone();
        let mut params = vec![self.classes.object(index)];
        params.extend(vec![Type::Dyn; METHOD_ARGUMENTS]);
        names
            .iter()
            .map(|name| {
                let mut helper =
                    helpers::Helper::new("agent_method", params.clone(), Type::Dyn, loc.clone());
                helper.function.name = format!("%{class}.{name}");
                let value = Expr::LibCall {
                    r#fn: if class == HTTPS {
                        "https.agentMethod"
                    } else {
                        "http.agentMethod"
                    }
                    .into(),
                    args: vec![
                        Expr::StrLit {
                            value: (*name).to_owned(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        },
                        Expr::DynFrom {
                            value: Box::new(helper.read(&helper.param(0))),
                            r#type: Type::Dyn,
                            loc: loc.clone(),
                        },
                        helper.read(&helper.param(1)),
                    ],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                };
                helper.function.body.push(Stmt::Return {
                    value: Some(value),
                    loc: loc.clone(),
                });
                helper.function
            })
            .collect()
    }

    /// `super.getName(options)` in a subclass of an Agent.
    pub(super) fn agent_super_call(
        &mut self,
        index: usize,
        call: Node,
        name: &str,
    ) -> Result<Option<Expr>, String> {
        let mut current = self.classes.definitions[index].base;
        while let Some(base) = current {
            let class = self.classes.definitions[base].name.clone();
            if !agent_methods(&class).contains(&name) {
                current = self.classes.definitions[base].base;
                continue;
            }
            let site = call.expression().expression();
            let object = self.this_expression(site)?;
            let mut args = vec![self.coerce(object, self.classes.object(base), site)?];
            for argument in call.arguments() {
                if argument.kind() == SyntaxKind::SpreadElement || args.len() > METHOD_ARGUMENTS {
                    return Err(self.refuse(
                        argument,
                        "super calls to an Agent method take up to three ordinary arguments",
                    ));
                }
                args.push(self.expected_expression(argument, Type::Dyn)?);
            }
            while args.len() <= METHOD_ARGUMENTS {
                args.push(self.undefined_value(call)?);
            }
            return Ok(Some(Expr::Call {
                callee: format!("%{class}.{name}"),
                args,
                r#type: Type::Dyn,
                loc: self.loc(call),
            }));
        }
        Ok(None)
    }

    pub(in crate::frontend) fn undefined_value(&mut self, site: Node) -> Result<Expr, String> {
        let undefined = Expr::UnitLit {
            unit: "undefined",
            r#type: Type::Undefined,
            loc: self.loc(site),
        };
        self.coerce(undefined, Type::Dyn, site)
    }

    /// The Agent a module shares between requests that name none.
    pub(in crate::frontend) fn global_agent(
        &mut self,
        node: Node,
        secure: bool,
    ) -> Result<Expr, String> {
        let index = self.node_http_agent_class(node, secure);
        let loc = self.loc(node);
        let mut fields = Vec::new();
        for (name, value) in [
            (
                "keepAlive",
                Expr::BoolLit {
                    value: true,
                    r#type: Type::Bool,
                    loc: loc.clone(),
                },
            ),
            (
                "scheduling",
                Expr::StrLit {
                    value: "lifo".into(),
                    r#type: Type::String,
                    loc: loc.clone(),
                },
            ),
            (
                "timeout",
                Expr::NumLit {
                    value: 5000.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: loc.clone(),
                },
            ),
            (
                "proxyEnv",
                Expr::UnitLit {
                    unit: "undefined",
                    r#type: Type::Undefined,
                    loc: loc.clone(),
                },
            ),
        ] {
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: name.into(),
                    r#type: Type::String,
                    loc: loc.clone(),
                },
                value: self.coerce(value, Type::Dyn, node)?,
            });
        }
        let agent = Expr::New {
            class_name: self.classes.definitions[index].name.clone(),
            args: vec![Expr::DynObjLit {
                fields,
                r#type: Type::Dyn,
                loc: loc.clone(),
            }],
            r#type: self.classes.object(index),
            loc,
        };
        self.coerce(agent, Type::Dyn, node)
    }

    pub(in crate::frontend) fn node_http_agent_class(&mut self, site: Node, secure: bool) -> usize {
        let name = if secure { HTTPS } else { HTTP };
        if let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == name)
        {
            return index;
        }
        let base = if secure {
            self.node_http_agent_class(site, false)
        } else {
            self.event_emitter_class(site)
        };
        let index = self.classes.definitions.len();
        self.classes.definitions.push(Definition {
            node: Node::NIL,
            name: name.into(),
            file: "<builtin>".into(),
            base: Some(base),
            resolved: true,
            resolving: false,
            signature: None,
            token: None,
            captures: Vec::new(),
        });
        let loc = self.loc(site);
        let names = agent_methods(name)
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        let base_name = self.classes.definitions[base].name.clone();
        self.classes.layouts.push(Some(ir::Class {
            name: name.into(),
            js_name: "Agent".into(),
            runtime: false,
            base: Some(base_name),
            fields: vec![],
            captures: vec![],
            methods: names.clone(),
            static_names: vec![],
            method_names: names,
            symbol_methods: vec![],
            symbol_brand: None,
            loc,
        }));
        // A subclass can reach the constructor and the prototype methods
        // without a direct `new`.
        for class in [base, index] {
            self.request_constructor(class)
                .expect("native Agent constructors have a fixed signature");
        }
        index
    }

    /// `for (const ctor of [A, B]) { class X extends ctor {} }`: the loop
    /// variable takes each listed class in turn. Returns the candidates'
    /// nearest common ancestor (the static layout base) when every element is
    /// a known class.
    pub(super) fn loop_class_heritage(&mut self, expression: Node) -> Option<usize> {
        if expression.kind() != SyntaxKind::Identifier {
            return None;
        }
        let symbol = self.checker.get_symbol_at_location(expression, false);
        if symbol.0 == 0 {
            return None;
        }
        let declaration = self.checker.sym(symbol).value_declaration;
        if !declaration.is_nil() && declaration.kind() == SyntaxKind::Parameter {
            return self.parameter_class_heritage(declaration);
        }
        if declaration.is_nil()
            || declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.name().kind() != SyntaxKind::Identifier
            || !declaration.parent().flags().intersects(NodeFlags::CONST)
            || declaration.parent().parent().kind() != SyntaxKind::ForOfStatement
        {
            return None;
        }
        let iterable = primitives::primitive_source(declaration.parent().parent().expression());
        if iterable.kind() != SyntaxKind::ArrayLiteralExpression {
            return None;
        }
        let mut candidates = Vec::new();
        for element in iterable.elements() {
            if element.kind() != SyntaxKind::Identifier {
                return None;
            }
            candidates.push(self.heritage_candidate(element)?);
        }
        self.common_class_ancestor(&candidates)
    }

    /// `function createErrorType(code, message, Base) { if (!Base) Base = Error;
    /// class NodeError extends Base {} }` (readable-stream): the parameter's
    /// classes are what every call site passes plus any class the body
    /// assigns to it; an omitted argument is allowed only with such a default.
    fn parameter_class_heritage(&mut self, parameter: Node) -> Option<usize> {
        let function = parameter.parent();
        if function.kind() != SyntaxKind::FunctionDeclaration
            || function.name().is_nil()
            || function.body().is_nil()
            || parameter.name().kind() != SyntaxKind::Identifier
            || !parameter.dot_dot_dot_token().is_nil()
            || !parameter.initializer().is_nil()
        {
            return None;
        }
        let name = parameter.name().text().to_string();
        let index = function
            .parameters()
            .into_iter()
            .position(|candidate| candidate == parameter)?;
        let mut assigned = Vec::new();
        let mut unsupported = false;
        fn visit(node: Node, name: &str, assigned: &mut Vec<Node>, unsupported: &mut bool) {
            if node.kind() == SyntaxKind::BinaryExpression
                && node.left().kind() == SyntaxKind::Identifier
                && node.left().text() == name
                && matches!(
                    node.operator_token().kind(),
                    SyntaxKind::EqualsToken
                        | SyntaxKind::BarBarEqualsToken
                        | SyntaxKind::QuestionQuestionEqualsToken
                )
            {
                if node.right().kind() == SyntaxKind::Identifier {
                    assigned.push(node.right());
                } else {
                    *unsupported = true;
                }
            }
            node.for_each_child(&mut |child| {
                visit(child, name, assigned, unsupported);
                false
            });
        }
        visit(function.body(), &name, &mut assigned, &mut unsupported);
        if unsupported {
            return None;
        }
        let mut candidates = Vec::new();
        for value in &assigned {
            candidates.push(self.heritage_candidate(*value)?);
        }
        let files = program::source_files().into_iter().collect::<Vec<_>>();
        let calls =
            super::super::parameter_imports::call_sites(self.checker, &files, function).ok()?;
        for call in calls {
            match call.arguments().into_iter().nth(index) {
                None if !assigned.is_empty() => {}
                Some(argument) if argument.kind() == SyntaxKind::Identifier => {
                    candidates.push(self.heritage_candidate(argument)?);
                }
                _ => return None,
            }
        }
        self.common_class_ancestor(&candidates)
    }

    fn heritage_candidate(&mut self, node: Node) -> Option<usize> {
        self.class_symbol(node)
            .or_else(|| self.native_binding_class(node))
    }

    fn common_class_ancestor(&mut self, candidates: &[usize]) -> Option<usize> {
        let first = *candidates.first()?;
        let chain = |lowerer: &Self, mut index: usize| {
            let mut chain = vec![index];
            while let Some(base) = lowerer.classes.definitions[index].base {
                chain.push(base);
                index = base;
            }
            chain
        };
        let chains = candidates
            .iter()
            .map(|candidate| chain(self, *candidate))
            .collect::<Vec<_>>();
        chain(self, first)
            .into_iter()
            .find(|ancestor| chains.iter().all(|chain| chain.contains(ancestor)))
    }

    pub(in crate::frontend) fn native_module_class(
        &mut self,
        node: Node,
        module: &str,
        member: &str,
    ) -> Option<usize> {
        Some(match (module, member) {
            ("http", "Agent") => self.node_http_agent_class(node, false),
            ("https", "Agent") => self.node_http_agent_class(node, true),
            ("console", "Console") => self.node_console_class(node),
            ("events", "EventEmitter") => self.event_emitter_class(node),
            (module, member) => {
                self.node_stream_class(node, node_streams::exported(module, member)?)
            }
        })
    }

    /// A native class read from its module object: `extends http.Agent`.
    pub(super) fn native_member_class(&mut self, node: Node) -> Option<usize> {
        if node.kind() != SyntaxKind::PropertyAccessExpression {
            return None;
        }
        let module = self.native_namespace(node.expression())?;
        self.native_module_class(node, module, node.name().text())
    }

    /// A local bound to a native module class member (`const { Agent } =
    /// require('http')`) before its declaration has been lowered.
    pub(super) fn native_binding_class(&mut self, node: Node) -> Option<usize> {
        let native = self.native_symbol(node);
        let (module, member) = self.native_functions.get(&native).cloned()?;
        let class = self.native_module_class(node, module, &member)?;
        self.classes.register_symbol(native, class);
        let resolved = self.symbol(node);
        if resolved != 0 {
            self.classes.register_symbol(resolved, class);
        }
        Some(class)
    }
}
