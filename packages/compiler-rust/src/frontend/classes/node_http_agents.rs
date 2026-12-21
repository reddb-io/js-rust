//! `node:http` / `node:https` Agent constructor identities for dependency-owned
//! subclasses (ssh2's SSHTTPAgent/SSHTTPSAgent). `https.Agent` extends
//! `http.Agent` exactly as in Node, so `instanceof` follows the same chain.
//! The constructors take Agent options but expose no pooling state yet; an
//! Agent passed to `http.request({ agent })` is refused at runtime.
use super::*;

pub(super) const HTTP: &str = "native_builtin_HttpAgent";
pub(super) const HTTPS: &str = "native_builtin_HttpsAgent";

impl Lowerer<'_> {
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
        let base = secure.then(|| self.node_http_agent_class(site, false));
        let index = self.classes.definitions.len();
        self.classes.definitions.push(Definition {
            node: Node::NIL,
            name: name.into(),
            file: "<builtin>".into(),
            base,
            resolved: true,
            resolving: false,
            signature: None,
            token: None,
            captures: Vec::new(),
        });
        let loc = self.loc(site);
        self.classes.layouts.push(Some(ir::Class {
            name: name.into(),
            js_name: "Agent".into(),
            runtime: false,
            base: base.map(|_| HTTP.to_string()),
            fields: vec![],
            captures: vec![],
            methods: vec![],
            method_names: vec![],
            symbol_methods: vec![],
            symbol_brand: None,
            loc,
        }));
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
        let calls = super::super::parameter_imports::call_sites(self.checker, &files, function).ok()?;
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

    /// A local bound to a native module class member (`const { Agent } =
    /// require('http')`) before its declaration has been lowered.
    pub(super) fn native_binding_class(&mut self, node: Node) -> Option<usize> {
        let native = self.native_symbol(node);
        let (module, member) = self.native_functions.get(&native).cloned()?;
        let class = match (module, member.as_str()) {
            ("http", "Agent") => self.node_http_agent_class(node, false),
            ("https", "Agent") => self.node_http_agent_class(node, true),
            ("stream", "Transform" | "PassThrough") => self.node_transform_class(node),
            ("stream", "Duplex") => self.node_duplex_class(node),
            ("stream", "Readable") => self.node_readable_class(node),
            ("stream", "Writable") => self.node_writable_class(node),
            ("console", "Console") => self.node_console_class(node),
            ("events", "EventEmitter") => self.event_emitter_class(node),
            _ => return None,
        };
        self.classes.register_symbol(native, class);
        let resolved = self.symbol(node);
        if resolved != 0 {
            self.classes.register_symbol(resolved, class);
        }
        Some(class)
    }
}
