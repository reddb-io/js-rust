//! Node stream class identities used by source-defined subclasses.
use super::*;

pub(super) const TRANSFORM: &str = "native_builtin_Transform";
pub(super) const DUPLEX: &str = "native_builtin_Duplex";
pub(super) const READABLE: &str = "native_builtin_Readable";
pub(super) const WRITABLE: &str = "native_builtin_Writable";

impl Lowerer<'_> {
    // A bundler's default-import helper can hide the constructor type.
    // Infer the layout only for a wrapper returning the argument or an
    // object containing it. class_heritage_value still executes the real
    // expression and checks its constructor identity at definition time.
    fn default_namespace_source(&mut self, owner: Node) -> Option<Node> {
        let wrapper = match owner.kind() {
            SyntaxKind::ElementAccessExpression
                if owner.argument_expression().kind() == SyntaxKind::StringLiteral
                    && owner.argument_expression().text() == "default" =>
            {
                owner.expression()
            }
            SyntaxKind::PropertyAccessExpression if owner.name().text() == "default" => {
                owner.expression()
            }
            _ => return None,
        };
        if wrapper.kind() != SyntaxKind::Identifier {
            return None;
        }
        let id = self.checker.get_symbol_at_location(wrapper, false);
        if id.0 == 0 {
            return None;
        }
        let variable = self.checker.sym(id).value_declaration;
        if variable.is_nil()
            || variable.kind() != SyntaxKind::VariableDeclaration
            || !variable.parent().flags().intersects(NodeFlags::CONST)
        {
            return None;
        }
        let init = variable.initializer();
        if init.is_nil()
            || init.kind() != SyntaxKind::CallExpression
            || init.arguments().len() != 1
            || init.expression().kind() != SyntaxKind::Identifier
        {
            return None;
        }
        let helper_id = self.symbol(init.expression());
        if helper_id == 0 {
            return None;
        }
        let helper = self.checker.sym(SymbolId(helper_id)).value_declaration;
        if helper.is_nil()
            || helper.kind() != SyntaxKind::FunctionDeclaration
            || helper.parameters().len() != 1
            || helper.body().is_nil()
            || helper.body().statements().len() != 1
        {
            return None;
        }
        let param = helper.parameters().get(0).name();
        if param.kind() != SyntaxKind::Identifier {
            return None;
        }
        let ret = helper.body().statements().get(0);
        if ret.kind() != SyntaxKind::ReturnStatement || ret.expression().is_nil() {
            return None;
        }
        let result = primitives::primitive_source(ret.expression());
        let obj = if result.kind() == SyntaxKind::ConditionalExpression {
            if result.when_true().kind() != SyntaxKind::Identifier
                || self.symbol(result.when_true()) != self.symbol(param)
            {
                return None;
            }
            result.when_false()
        } else {
            result
        };
        if obj.kind() != SyntaxKind::ObjectLiteralExpression || obj.properties().len() != 1 {
            return None;
        }
        let prop = obj.properties().get(0);
        if prop.kind() != SyntaxKind::PropertyAssignment
            || prop.name().text() != "default"
            || prop.initializer().kind() != SyntaxKind::Identifier
            || self.symbol(prop.initializer()) != self.symbol(param)
        {
            return None;
        }
        Some(init.arguments().get(0))
    }

    pub(super) fn native_stream_heritage(&mut self, node: Node) -> Option<usize> {
        if node.kind() != SyntaxKind::PropertyAccessExpression
            || !parameter_abi::is_javascript(node)
        {
            return None;
        }
        let owner = node.expression();
        let direct = self.native_namespace(owner);
        let namespace = direct.or_else(|| {
            let source = self.default_namespace_source(owner)?;
            self.native_namespace(source)
        })?;
        if namespace != "stream" {
            return None;
        }
        match node.name().text() {
            "Transform" => Some(self.node_transform_class(node)),
            "Duplex" => Some(self.node_duplex_class(node)),
            "Readable" => Some(self.node_readable_class(node)),
            "Writable" => Some(self.node_writable_class(node)),
            _ => None,
        }
    }

    fn standard_node_stream_class(&self, symbol: u32, name: &str) -> bool {
        if symbol == 0 {
            return false;
        }
        let info = self.checker.sym(SymbolId(symbol));
        info.name.as_ref() == name
            && info.declarations.iter().copied().any(|declaration| {
                if declaration.kind() != SyntaxKind::ClassDeclaration
                    || !source_file_info(get_source_file_of_node(declaration))
                        .file_name
                        .replace('\\', "/")
                        .ends_with("/@types/node/stream.d.ts")
                {
                    return false;
                }
                let mut owner = declaration.parent();
                while !owner.is_nil() {
                    if owner.kind() == SyntaxKind::ModuleDeclaration
                        && owner.name().kind() == SyntaxKind::StringLiteral
                        && matches!(owner.name().text(), "stream" | "node:stream")
                    {
                        return true;
                    }
                    owner = owner.parent();
                }
                false
            })
    }

    pub(super) fn standard_node_transform(&self, symbol: u32) -> bool {
        self.standard_node_stream_class(symbol, "Transform")
            || self.standard_node_stream_class(symbol, "PassThrough")
    }

    pub(super) fn standard_node_readable(&self, symbol: u32) -> bool {
        self.standard_node_stream_class(symbol, "Readable")
    }

    pub(super) fn standard_node_duplex(&self, symbol: u32) -> bool {
        self.standard_node_stream_class(symbol, "Duplex")
    }

    pub(super) fn standard_node_writable(&self, symbol: u32) -> bool {
        self.standard_node_stream_class(symbol, "Writable")
    }

    fn node_stream_class(&mut self, site: Node, name: &str, class_name: &str) -> usize {
        if let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == class_name)
        {
            return index;
        }
        let base = self.event_emitter_class(site);
        let index = self.classes.definitions.len();
        self.classes.definitions.push(Definition {
            node: Node::NIL,
            name: class_name.into(),
            file: "<builtin>".into(),
            base: Some(base),
            resolved: true,
            resolving: false,
            signature: None,
            token: None,
            captures: Vec::new(),
        });
        let loc = self.loc(site);
        self.classes.layouts.push(Some(ir::Class {
            name: class_name.into(),
            js_name: name.into(),
            runtime: false,
            base: Some(event_emitters::CLASS.into()),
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

    pub(in crate::frontend) fn node_transform_class(&mut self, site: Node) -> usize {
        self.node_stream_class(site, "Transform", TRANSFORM)
    }

    pub(in crate::frontend) fn node_duplex_class(&mut self, site: Node) -> usize {
        if let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == DUPLEX)
        {
            return index;
        }
        let base = self.node_readable_class(site);
        let index = self.classes.definitions.len();
        self.classes.definitions.push(Definition {
            node: Node::NIL,
            name: DUPLEX.into(),
            file: "<builtin>".into(),
            base: Some(base),
            resolved: true,
            resolving: false,
            signature: None,
            token: None,
            captures: Vec::new(),
        });
        let loc = self.loc(site);
        self.classes.layouts.push(Some(ir::Class {
            name: DUPLEX.into(),
            js_name: "Duplex".into(),
            runtime: false,
            base: Some(READABLE.into()),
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

    pub(in crate::frontend) fn node_readable_class(&mut self, site: Node) -> usize {
        self.node_stream_class(site, "Readable", READABLE)
    }

    pub(in crate::frontend) fn node_writable_class(&mut self, site: Node) -> usize {
        self.node_stream_class(site, "Writable", WRITABLE)
    }
}
