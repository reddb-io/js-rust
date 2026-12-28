//! Node stream class identities used by source-defined subclasses.
use super::*;

pub(in crate::frontend) const READABLE: &str = "native_builtin_Readable";
pub(in crate::frontend) const WRITABLE: &str = "native_builtin_Writable";

const DUPLEX: &str = "native_builtin_Duplex";
const TRANSFORM: &str = "native_builtin_Transform";
const READ_STREAM: &str = "native_builtin_ReadStream";
const WRITE_STREAM: &str = "native_builtin_WriteStream";
const ZLIB: &str = "native_builtin_Zlib";

/// A stream class: the module that exports it, its name, the class it extends
/// and how many arguments its constructor takes.
struct StreamClass(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    usize,
);
/// A program has all of them or none.
const CLASSES: [StreamClass; builtins::STREAM_CLASSES.len()] = [
    StreamClass("stream", "Readable", READABLE, event_emitters::CLASS, 1),
    StreamClass("stream", "Writable", WRITABLE, event_emitters::CLASS, 1),
    StreamClass("stream", "Duplex", DUPLEX, READABLE, 1),
    StreamClass("stream", "Transform", TRANSFORM, DUPLEX, 1),
    StreamClass(
        "stream",
        "PassThrough",
        "native_builtin_PassThrough",
        TRANSFORM,
        1,
    ),
    StreamClass("fs", "ReadStream", READ_STREAM, READABLE, 2),
    StreamClass("fs", "WriteStream", WRITE_STREAM, WRITABLE, 2),
    StreamClass("internal/zlib", "Zlib", ZLIB, TRANSFORM, 1),
    StreamClass("zlib", "Deflate", "native_builtin_Deflate", ZLIB, 1),
    StreamClass("zlib", "Inflate", "native_builtin_Inflate", ZLIB, 1),
    StreamClass("zlib", "Gzip", "native_builtin_Gzip", ZLIB, 1),
    StreamClass("zlib", "Gunzip", "native_builtin_Gunzip", ZLIB, 1),
    StreamClass("zlib", "DeflateRaw", "native_builtin_DeflateRaw", ZLIB, 1),
    StreamClass("zlib", "InflateRaw", "native_builtin_InflateRaw", ZLIB, 1),
    StreamClass("zlib", "Unzip", "native_builtin_Unzip", ZLIB, 1),
];
/// Whether `name` is the layout of a stream class.
pub(super) fn is_class(name: &str) -> bool {
    CLASSES
        .iter()
        .any(|StreamClass(_, _, class, ..)| *class == name)
}

/// Members that only the file streams have.
const FILE_ACCESSORS: &[&str] = &["autoClose", "pending"];
const FILE_METHODS: &[&str] = &["open", "close", "destroySoon"];
/// Methods that only the zlib streams have.
const ZLIB_METHODS: &[&str] = &["reset", "flush", "close", "_processChunk", "params"];

/// What a stream calls on itself, which a subclass can override.
pub(in crate::frontend) const HOOKS: &[&str] = &[
    "_construct",
    "_read",
    "_write",
    "_writev",
    "_final",
    "_destroy",
    "_transform",
    "_flush",
    "flush",
    "read",
    "push",
    "write",
    "end",
    "uncork",
    "destroy",
    "pause",
    "resume",
    "pipe",
    "unpipe",
    "emit",
    "on",
    "once",
    "off",
    "removeListener",
    "prependListener",
    "listenerCount",
    "allowHalfOpen",
];

/// The accessors of the stream prototypes. An assignment to one of them does
/// not create a field.
const ACCESSORS: &[&str] = &[
    "readable",
    "readableDidRead",
    "readableAborted",
    "readableHighWaterMark",
    "readableBuffer",
    "readableFlowing",
    "readableLength",
    "readableObjectMode",
    "readableEncoding",
    "readableEnded",
    "writable",
    "writableHighWaterMark",
    "writableObjectMode",
    "writableBuffer",
    "writableLength",
    "writableFinished",
    "writableCorked",
    "writableEnded",
    "writableNeedDrain",
    "writableAborted",
    "allowHalfOpen",
    "destroyed",
    "closed",
    "errored",
    "_readableState",
    "_writableState",
];
const METHODS: &[&str] = &[
    "destroy",
    "_undestroy",
    "_destroy",
    "push",
    "unshift",
    "isPaused",
    "setEncoding",
    "read",
    "_read",
    "pipe",
    "unpipe",
    "resume",
    "pause",
    "wrap",
    "iterator",
    "compose",
    "map",
    "asIndexedPairs",
    "filter",
    "forEach",
    "toArray",
    "some",
    "find",
    "every",
    "flatMap",
    "drop",
    "take",
    "reduce",
    "write",
    "cork",
    "uncork",
    "setDefaultEncoding",
    "_write",
    "_writev",
    "end",
    "_final",
    "_transform",
    "_flush",
    "removeAllListeners",
    "listeners",
    "rawListeners",
    "eventNames",
    "setMaxListeners",
    "getMaxListeners",
    "listenerCount",
];

/// The class that a builtin module exports as `member`.
pub(in crate::frontend) fn exported(module: &str, member: &str) -> Option<&'static str> {
    let module = module.trim_start_matches("node:");
    let member = match (module, member) {
        ("fs", "FileReadStream") => "ReadStream",
        ("fs", "FileWriteStream") => "WriteStream",
        (_, member) => member,
    };
    CLASSES
        .iter()
        .find(|StreamClass(owner, name, ..)| *owner == module && *name == member)
        .map(|StreamClass(_, _, class, ..)| *class)
}
pub(in crate::frontend) fn is_stream(class: &str) -> bool {
    argument_count(class) != 0
}
/// The arguments that the constructor of a stream class takes.
pub(super) fn argument_count(class: &str) -> usize {
    CLASSES
        .iter()
        .find(|StreamClass(_, _, own, ..)| *own == class)
        .map_or(0, |StreamClass(.., count)| *count)
}
/// Whether the program names a stream class of `module` or a function that
/// creates one. Only the classes of `stream` are what their module is for.
fn classes_named(module: &str) -> bool {
    let names: &[&str] = match module {
        "fs" => &["ReadStream", "WriteStream"],
        "zlib" => &["Deflate", "Inflate", "Gzip", "Gunzip", "Unzip"],
        _ => return true,
    };
    program::source_files().into_iter().any(|file| {
        !source_file_info(file).file_name.ends_with(".d.ts") && {
            let text = source_file_text(file);
            names.iter().any(|name| text.contains(name))
        }
    })
}

impl ClassGraph {
    /// The stream class that `class` is or extends.
    pub(in crate::frontend) fn stream_base(&self, class: &str) -> Option<&'static str> {
        [READABLE, WRITABLE]
            .into_iter()
            .find(|base| self.subclass(class, base))
    }

    /// Whether an instance inherits `name` from a stream class.
    pub(in crate::frontend) fn stream_slot(&self, class: &str, name: &str) -> bool {
        self.stream_accessor(class, name) || self.stream_method(class, name)
    }

    fn file_stream(&self, class: &str) -> bool {
        self.subclass(class, READ_STREAM) || self.subclass(class, WRITE_STREAM)
    }

    fn stream_method(&self, class: &str, name: &str) -> bool {
        METHODS.contains(&name) && self.stream_base(class).is_some()
            || FILE_METHODS.contains(&name) && self.file_stream(class)
            || ZLIB_METHODS.contains(&name) && self.subclass(class, ZLIB)
    }

    /// Whether an assignment to `this.name` runs an inherited accessor.
    pub(in crate::frontend) fn stream_accessor(&self, class: &str, name: &str) -> bool {
        ACCESSORS.contains(&name) && self.stream_base(class).is_some()
            || FILE_ACCESSORS.contains(&name) && self.file_stream(class)
            || name == "_closed" && self.subclass(class, ZLIB)
    }

    fn declares_static(&self, class: usize, name: &str) -> bool {
        let mut current = Some(class);
        while let Some(index) = current {
            let definition = &self.definitions[index];
            if !definition.node.is_nil()
                && definition.node.members().into_iter().any(|member| {
                    member.modifier_flags().intersects(ModifierFlags::STATIC)
                        && !member.name().is_nil()
                        && member.name().kind() == SyntaxKind::Identifier
                        && member.name().text() == name
                })
            {
                return true;
            }
            current = definition.base;
        }
        false
    }

    pub(in crate::frontend) fn has_streams(&self) -> bool {
        self.definition_index_for_name(READABLE).is_some()
    }

    /// Whether the object of `module` carries its stream classes.
    pub(in crate::frontend) fn exports_streams(&self, module: &str) -> bool {
        self.has_streams() || classes_named(module)
    }
}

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
        let class = exported(namespace, node.name().text())?;
        Some(self.node_stream_class(node, class))
    }

    /// A method or accessor that an instance inherits from a stream class: the
    /// operation runs on the erased stream. TypeScript gets the declared type.
    pub(in crate::frontend) fn stream_member(
        &mut self,
        node: Node,
        member: Node,
        class: &str,
    ) -> Result<Option<Expr>, String> {
        if member.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let name = member.name().text().to_string();
        let call = node != member;
        let inherited = if self.classes.stream_base(class).is_some() {
            self.classes.stream_method(class, &name)
                || !call && self.classes.stream_accessor(class, &name)
        } else {
            matches!(name.as_str(), "eventNames" | "rawListeners")
                && self.classes.subclass(class, event_emitters::CLASS)
        };
        if !inherited {
            return Ok(None);
        }
        let mut index = self.classes.definition_index_for_name(class);
        if member.expression().kind() == SyntaxKind::SuperKeyword {
            index = index.and_then(|index| self.classes.definitions[index].base);
        } else if self.field_type(class, &name).is_some() {
            return Ok(None);
        }
        let Some(index) = index else { return Ok(None) };
        if self.classes.method(index, &name).is_some()
            || self.classes.accessor(index, &name).is_some()
        {
            return Ok(None);
        }
        match self.erased_operation(node)? {
            Some(value) => self.stream_result(value, node).map(Some),
            None => Ok(None),
        }
    }

    /// The result of an erased stream operation as the type that TypeScript
    /// declares for it. A function stays a value.
    pub(in crate::frontend) fn stream_result(
        &mut self,
        value: Expr,
        node: Node,
    ) -> Result<Expr, String> {
        if node.parent().kind() == SyntaxKind::ExpressionStatement {
            return Ok(value);
        }
        let access = node.kind() != SyntaxKind::CallExpression;
        match self.ty(node) {
            Ok(ty)
                if (access && matches!(ty, Type::Bool | Type::F64)
                    || !parameter_abi::is_javascript(node))
                    && !matches!(ty, Type::Dyn | Type::Void | Type::Func { .. }) =>
            {
                self.coerce(value, ty, node)
            }
            _ => Ok(value),
        }
    }

    /// `Readable.from(...)`, also through a class that extends one.
    pub(in crate::frontend) fn stream_static_call(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        if callee.kind() != SyntaxKind::PropertyAccessExpression || callee.name().text() != "from" {
            return Ok(None);
        }
        let owner = callee.expression();
        let index = match self.class_symbol(owner) {
            Some(index) => index,
            None => {
                let symbol = self.native_symbol(owner);
                let Some((module, member)) = self.native_functions.get(&symbol).cloned() else {
                    return Ok(None);
                };
                match exported(module, &member) {
                    Some(class) => self.node_stream_class(node, class),
                    None => return Ok(None),
                }
            }
        };
        let name = self.classes.definitions[index].name.clone();
        if self.classes.stream_base(&name).is_none() || self.classes.declares_static(index, "from")
        {
            return Ok(None);
        }
        let spread = node
            .arguments()
            .into_iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement);
        if owner.kind() != SyntaxKind::Identifier || spread {
            return match self.erased_operation(node)? {
                Some(value) => self.stream_result(value, node).map(Some),
                None => Ok(None),
            };
        }
        // An imported class has no storage to read: name the class itself.
        let class = self.class_ref(index, owner, None)?;
        let value = Expr::DynInvoke {
            recv: Box::new(self.coerce(class, Type::Dyn, owner)?),
            callee_name: destructuring::spelled(callee),
            method: "from".into(),
            optional: false,
            args: self.dynamic_call_arguments(node)?,
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        self.stream_result(value, node).map(Some)
    }

    /// Initializes `this` with the options of the constructor.
    pub(super) fn stream_constructor(&mut self, index: usize, function: &mut Function) {
        let class = &self.classes.definitions[index].name;
        let StreamClass(_, kind, _, _, count) = CLASSES
            .iter()
            .find(|StreamClass(_, _, own, ..)| own == class)
            .expect("a stream class");
        let loc = function.loc.clone();
        let read = |slot: usize| Expr::VarRef {
            local_id: format!("p{slot}"),
            r#type: function.params[slot].r#type.clone(),
            loc: loc.clone(),
        };
        let expr = Expr::LibCall {
            r#fn: "nodeStream.construct".into(),
            args: [
                read(0),
                Expr::StrLit {
                    value: (*kind).into(),
                    r#type: Type::String,
                    loc: loc.clone(),
                },
            ]
            .into_iter()
            .chain((1..=*count).map(read))
            .collect(),
            r#type: Type::Void,
            loc: loc.clone(),
        };
        function.body.push(Stmt::Expression { expr, loc });
    }

    fn standard_node_stream_class(&self, symbol: u32, module: &str, name: &str) -> bool {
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
                        .ends_with(&format!("/@types/node/{module}.d.ts"))
                {
                    return false;
                }
                let mut owner = declaration.parent();
                while !owner.is_nil() {
                    if owner.kind() == SyntaxKind::ModuleDeclaration
                        && owner.name().kind() == SyntaxKind::StringLiteral
                        && owner.name().text().trim_start_matches("node:") == module
                    {
                        return true;
                    }
                    owner = owner.parent();
                }
                false
            })
    }

    /// The stream class that a symbol of `@types/node` declares.
    pub(super) fn standard_node_stream(&self, symbol: u32) -> Option<&'static str> {
        CLASSES
            .iter()
            .find(|StreamClass(module, name, ..)| {
                self.standard_node_stream_class(symbol, module, name)
            })
            .map(|StreamClass(_, _, class, ..)| *class)
    }

    pub(in crate::frontend) fn node_stream_class(&mut self, site: Node, class: &str) -> usize {
        if let Some(index) = self.classes.definition_index_for_name(class) {
            return index;
        }
        self.event_emitter_class(site);
        for StreamClass(_, js_name, name, base, _) in CLASSES {
            let base_index = self.classes.definition_index_for_name(base);
            self.classes.definitions.push(Definition {
                node: Node::NIL,
                name: name.into(),
                file: "<builtin>".into(),
                base: base_index,
                resolved: true,
                resolving: false,
                signature: None,
                token: None,
                captures: Vec::new(),
            });
            let loc = self.loc(site);
            self.classes.layouts.push(Some(ir::Class {
                name: name.into(),
                js_name: js_name.into(),
                runtime: false,
                base: Some(base.into()),
                fields: vec![],
                captures: vec![],
                methods: vec![],
                static_names: vec![],
                method_names: vec![],
                symbol_methods: vec![],
                symbol_brand: None,
                loc,
            }));
        }
        // A stream reports Error objects of its own.
        let _ = self.ensure_exception_classes(site);
        self.classes
            .definition_index_for_name(class)
            .expect("every stream class was defined")
    }
}
