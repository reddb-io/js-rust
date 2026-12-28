//! Source receivers are values, separate from ordinary function argument slots.
use super::*;
use source_frontend::prelude::{SymbolId, get_source_file_of_node};

#[derive(Clone, Copy)]
pub(super) enum Boundary {
    Namespace,
    Getter,
}
impl Boundary {
    fn reason(self) -> &'static str {
        match self {
            Self::Namespace => "namespace method this requires a native namespace receiver",
            Self::Getter => "getter-returned callable this requires a retained accessor reference",
        }
    }
}
#[derive(Clone)]
pub(super) struct PendingCall {
    pub ty: Type,
    pub loc: Loc,
    pub boundary: Boundary,
}

/// Parentheses and type-only assertions retain a JavaScript call reference.
pub(super) fn reference_node(mut node: Node) -> Node {
    while !node.is_nil()
        && matches!(
            node.kind(),
            SyntaxKind::ParenthesizedExpression
                | SyntaxKind::AsExpression
                | SyntaxKind::TypeAssertionExpression
                | SyntaxKind::SatisfiesExpression
        )
    {
        node = node.expression();
    }
    node
}

pub(super) fn parameters(node: Node) -> Vec<Node> {
    node.parameters()
        .into_iter()
        .filter(|p| p.name().text() != "this")
        .collect()
}

/// Arrows borrow their enclosing receiver; ordinary nested functions and classes
/// introduce a new receiver. Include parameter defaults in the owning scope.
pub(super) fn reads_this(node: Node) -> bool {
    fn visit(node: Node, root: bool) -> bool {
        // `super.m()` in an arrow reads the enclosing method's receiver too.
        if matches!(
            node.kind(),
            SyntaxKind::ThisKeyword | SyntaxKind::SuperKeyword
        ) {
            return true;
        }
        // `new.target` is read from the instance under construction.
        if node.kind() == SyntaxKind::MetaProperty && node.keyword_token() == SyntaxKind::NewKeyword
        {
            return true;
        }
        if !root
            && matches!(
                node.kind(),
                SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
            )
        {
            // A class body has its own receiver, but its heritage expression
            // is evaluated in the enclosing scope (e.g. class extends this).
            return node.heritage_clauses().nodes().into_iter().any(|clause| {
                clause
                    .types()
                    .nodes()
                    .into_iter()
                    .any(|base| visit(base.expression(), false))
            });
        }
        if !root
            && matches!(
                node.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::ClassDeclaration
                    | SyntaxKind::ClassExpression
                    | SyntaxKind::MethodDeclaration
                    | SyntaxKind::GetAccessor
                    | SyntaxKind::SetAccessor
            )
        {
            return false;
        }
        let mut found = false;
        node.for_each_child(&mut |child| {
            found |= visit(child, false);
            false
        });
        found
    }
    visit(node, true)
}

pub(super) fn strict(node: Node) -> bool {
    let file = get_source_file_of_node(node);
    let info = source_file_info(file);
    let filename = info.file_name.to_string();
    let path = std::path::Path::new(&filename);
    let extension = path.extension().and_then(|ext| ext.to_str());
    if matches!(extension, Some("js" | "ts")) && package_type_module(path) {
        return true;
    }
    let format = program::get_source_file_meta_data(&info.path).implied_node_format;
    if !commonjs::is_module(file)
        && (info.file_name.ends_with(".mjs")
            || info.file_name.ends_with(".mts")
            || (!info.external_module_indicator.is_nil() && info.external_module_indicator != file)
            || format == source_frontend::prelude::ModuleKind::ES_NEXT)
    {
        return true;
    }
    let mut scope = node;
    while !scope.is_nil() {
        if matches!(
            scope.kind(),
            SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
        ) {
            return true;
        }
        let block = if scope.kind() == SyntaxKind::SourceFile {
            scope
        } else {
            scope.body()
        };
        if !block.is_nil() && matches!(block.kind(), SyntaxKind::Block | SyntaxKind::SourceFile) {
            for stmt in block.statements() {
                if stmt.kind() != SyntaxKind::ExpressionStatement
                    || stmt.expression().kind() != SyntaxKind::StringLiteral
                {
                    break;
                }
                let expression = stmt.expression();
                let text = source_frontend::ast::source_file_text(file);
                let raw = text
                    .get(expression.pos().max(0) as usize..expression.end() as usize)
                    .unwrap_or("");
                // Escaped text with the same cooked value is not a strict directive.
                if expression.text() == "use strict"
                    && (raw.ends_with("\"use strict\"") || raw.ends_with("'use strict'"))
                {
                    return true;
                }
            }
        }
        scope = scope.parent();
    }
    false
}

pub(super) fn package_type_module(path: &std::path::Path) -> bool {
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<std::path::PathBuf, bool>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let Some(directory) = path.parent() else {
        return false;
    };
    CACHE.with(|cache| {
        if let Some(value) = cache.borrow().get(directory) {
            return *value;
        }
        let module = directory
            .ancestors()
            .find_map(|ancestor| {
                let package = ancestor.join("package.json");
                if !crate::incremental::inputs::is_file(&package) {
                    return None;
                }
                let value = crate::incremental::inputs::read(package)
                    .ok()
                    .and_then(|contents| {
                        serde_json::from_slice::<serde_json::Value>(&contents).ok()
                    });
                Some(
                    value
                        .and_then(|value| {
                            value
                                .get("type")
                                .and_then(serde_json::Value::as_str)
                                .map(|kind| kind == "module")
                        })
                        .unwrap_or(false),
                )
            })
            .unwrap_or(false);
        cache.borrow_mut().insert(directory.to_path_buf(), module);
        module
    })
}

impl Lowerer<'_> {
    pub(super) fn initialize_receiver(&mut self, node: Node) -> Result<Vec<Stmt>, String> {
        if !reads_this(node) {
            return Ok(vec![]);
        }
        if !strict(node) {
            // Sloppy-mode receiver: undefined/null become the global object
            // and objects pass through. Primitive receivers would be boxed;
            // that boxing is not ported and throws JSR1031.
            let loc = self.loc(node);
            let incoming = || Expr::LibCall {
                r#fn: "dyn.this".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: loc.clone(),
            };
            let value = Expr::Ternary {
                cond: Box::new(Expr::DynTest {
                    value: Box::new(incoming()),
                    test: "nullish".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: loc.clone(),
                }),
                then: Box::new(Expr::Intrinsic {
                    name: "global.object".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }),
                else_: Box::new(Expr::LibCall {
                    r#fn: "dyn.sloppyReceiver".into(),
                    args: vec![incoming()],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }),
                r#type: Type::Dyn,
                loc,
            };
            return self.receiver_local(node, value);
        }
        self.receiver_local(
            node,
            Expr::LibCall {
                r#fn: "dyn.this".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(node),
            },
        )
    }
    pub(super) fn initialize_module_arrow_receiver(
        &mut self,
        node: Node,
    ) -> Result<Vec<Stmt>, String> {
        if commonjs::is_module(get_source_file_of_node(node)) || !strict(node) {
            return Err(self.refuse(
                node,
                "top-level arrow this requires an ESM undefined receiver",
            ));
        }
        let value = self.coerce(
            Expr::UnitLit {
                unit: "undefined",
                r#type: Type::Undefined,
                loc: self.loc(node),
            },
            Type::Dyn,
            node,
        )?;
        self.receiver_local(node, value)
    }
    fn receiver_local(&mut self, node: Node, init: Expr) -> Result<Vec<Stmt>, String> {
        let local = Local {
            id: "source_this".into(),
            name: "this".into(),
            r#type: Type::Dyn,
            mutable: false,
            boxed: false,
        };
        self.locals.push(local.clone());
        self.instance_this = Some(local.clone());
        Ok(vec![Stmt::VarDecl {
            local_id: local.id,
            init,
            loc: self.loc(node),
        }])
    }

    pub(super) fn function_receiver_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        // `Array.apply(thisArg, list)` (redeyed): the Array constructor
        // called with a runtime-sized argument list.
        let callee = node.expression();
        if callee.kind() == SyntaxKind::PropertyAccessExpression
            && callee.name().text() == "apply"
            && callee.expression().kind() == SyntaxKind::Identifier
            && {
                let array = self.symbol(callee.expression());
                self.primitive_symbol(array, "Array", None)
            }
            && let [receiver, list] = node.arguments().into_iter().collect::<Vec<_>>().as_slice()
            && receiver.kind() != SyntaxKind::SpreadElement
            && list.kind() != SyntaxKind::SpreadElement
        {
            let receiver = self.expression(*receiver)?;
            let list = self.expression(*list)?;
            let list = self.coerce(list, Type::Dyn, node)?;
            let value = Expr::LibCall {
                r#fn: "dyn.arrayApply".into(),
                args: vec![list],
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            let value = Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: receiver,
                    loc: self.loc(node),
                }],
                result: Box::new(value),
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            return Ok(Some(match self.ty(node) {
                Ok(Type::Dyn) | Err(_) => value,
                Ok(view) => self.coerce(value, view, node)?,
            }));
        }
        // `Array.prototype.slice.call(arguments, 1)` (esprima, and ES5 code
        // generally): the borrowed Array method invoked on its receiver.
        let member = node.expression();
        if member.kind() == SyntaxKind::PropertyAccessExpression
            && member.name().text() == "call"
            && member.expression().kind() == SyntaxKind::PropertyAccessExpression
            && {
                let method = member.expression();
                let prototype = method.expression();
                prototype.kind() == SyntaxKind::PropertyAccessExpression
                    && prototype.name().text() == "prototype"
                    && prototype.expression().kind() == SyntaxKind::Identifier
                    && {
                        let array = self.symbol(prototype.expression());
                        self.primitive_symbol(array, "Array", None)
                    }
                    && matches!(
                        method.name().text(),
                        "slice"
                            | "indexOf"
                            | "join"
                            | "concat"
                            | "map"
                            | "filter"
                            | "forEach"
                            | "some"
                            | "every"
                            | "reduce"
                            | "includes"
                    )
            }
            && let Some((target, rest)) = node
                .arguments()
                .into_iter()
                .collect::<Vec<_>>()
                .split_first()
            && target.kind() != SyntaxKind::SpreadElement
            && rest
                .iter()
                .all(|argument| argument.kind() != SyntaxKind::SpreadElement)
        {
            let method = member.expression().name().text().to_string();
            let receiver = self.expression(*target)?;
            let receiver = self.coerce(receiver, Type::Dyn, *target)?;
            let args = rest
                .iter()
                .map(|argument| self.expected_expression(*argument, Type::Dyn))
                .collect::<Result<Vec<_>, _>>()?;
            // The receiver need not be an array: the standard method itself is
            // called on whatever `arguments`, string or array-like it is given.
            let prototype = Expr::LibCall {
                r#fn: "dyn.arrayPrototype".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(member.expression()),
            };
            let key = self.string_literal(&method, member.expression());
            let function = self.dynamic_get(member.expression(), prototype, key);
            let args = std::iter::once(receiver).chain(args).collect();
            let value = Expr::DynInvoke {
                recv: Box::new(function),
                method: "call".into(),
                callee_name: format!("Array.prototype.{method}"),
                optional: false,
                args,
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            return Ok(Some(match self.ty(node) {
                Ok(Type::Dyn | Type::Void | Type::Undefined) | Err(_) => value,
                Ok(view) => self.coerce(value, view, node)?,
            }));
        }
        if let Some(value) = self.array_prototype_push_apply(node)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.array_splice_method_call(node)? {
            return Ok(Some(value));
        }
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !matches!(member.name().text(), "call" | "apply")
        {
            return Ok(None);
        }
        let id = self.symbol(member.name());
        if id == 0 {
            return Ok(None);
        }
        let symbol = self.checker.sym(SymbolId(id));
        // Custom own methods named call/apply retain their ordinary property ABI.
        if symbol.declarations.is_empty()
            || !symbol.declarations.iter().all(|decl| {
                let file = source_file_info(get_source_file_of_node(*decl));
                crate::project::standard_lib_name(&file.file_name).is_some()
                    && decl.parent().kind() == SyntaxKind::InterfaceDeclaration
                    && matches!(decl.parent().name().text(), "Function" | "CallableFunction")
            })
        {
            return Ok(None);
        }
        let target = self.expression(member.expression())?;
        let target = self.callable_body(target, node)?;
        // A hoisted `var toString = Object.prototype.toString` read inside a
        // function is `Func | undefined`; the dynamic call throws on undefined.
        let nullable_function = matches!(target.ty(), Type::Union { union_id }
            if self.unions[union_id].arms.iter().all(|arm| {
                matches!(arm, Type::Func { .. } | Type::Undefined | Type::Null)
            }) && self.unions[union_id].arms.iter().any(|arm| matches!(arm, Type::Func { .. })));
        if !matches!(target.ty(), Type::Func { .. } | Type::Dyn) && !nullable_function {
            return Ok(None);
        }
        let recv = self.coerce(target, Type::Dyn, node)?;
        // `helper.call(context, ...params, options)` (Recker's template
        // helpers) is `helper.apply(context, [...params, options])`.
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if member.name().text() == "call"
            && arguments.len() > 1
            && arguments[0].kind() != SyntaxKind::SpreadElement
            && arguments[1..]
                .iter()
                .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
        {
            let this_arg = self.expected_expression(arguments[0], Type::Dyn)?;
            let rest = self.array_spread_elements(
                node,
                arguments[1..].to_vec(),
                Type::Array {
                    elem: Box::new(Type::Dyn),
                },
            )?;
            let rest = self.coerce(rest, Type::Dyn, node)?;
            return Ok(Some(Expr::DynInvoke {
                recv: Box::new(recv),
                method: "apply".into(),
                callee_name: "apply".into(),
                optional: false,
                args: vec![this_arg, rest],
                r#type: Type::Dyn,
                loc: self.loc(node),
            }));
        }
        let args = node
            .arguments()
            .into_iter()
            .map(|arg| {
                if arg.kind() == SyntaxKind::SpreadElement {
                    return Err(self.refuse(arg, "iterable receiver-call spreads are not ported"));
                }
                self.expected_expression(arg, Type::Dyn)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Expr::DynInvoke {
            recv: Box::new(recv),
            method: member.name().text().into(),
            callee_name: member.name().text().into(),
            optional: false,
            args,
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }
}

impl Lowerer<'_> {
    /// Implicit method receivers obey the same erasure fences as explicit values.
    /// Run after reachability closes, when every possible function target is known.
    pub(super) fn validate_call_receivers(&self, functions: &[Function]) -> Result<(), String> {
        let targets = ir::receiver_aware_function_types(functions);
        // Keep the first diagnostic stable for normal builds. With phase
        // tracing enabled, report every affected call in this traversal.
        let trace = std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|v| v == "1");
        let mut failure = None;
        for PendingCall { ty, loc, boundary } in self.receiver_calls.iter() {
            if targets.contains(ty) || (*ty == Type::Dyn && !targets.is_empty()) {
                let message = format!(
                    "JSRN1001: {}:{}..{}: {}; native subset only, no fallback",
                    loc.file,
                    loc.start,
                    loc.end,
                    boundary.reason()
                );
                if !trace {
                    return Err(message);
                }
                eprintln!("js-rust: receiver diagnostic: {message}");
                failure.get_or_insert(message);
            }
        }
        for function in functions {
            function.visit_expressions(&mut |value| {
                if failure.is_some() && !trace {
                    return;
                }
                let (callee, loc) = match value {
                    Expr::CallValue { callee, loc, .. } if targets.contains(&callee.ty()) => {
                        (callee, loc)
                    }
                    Expr::DynCall { callee, loc, .. } if !targets.is_empty() => (callee, loc),
                    _ => return,
                };
                if let Some(receiver) = callee.call_receiver()
                    && let Some(reason) = self.dynamic_erasure_reason(&receiver.ty())
                {
                    let message = format!(
                        "JSRN1001: {}:{}..{}: {} (call receiver); native subset only, no fallback",
                        loc.file, loc.start, loc.end, reason
                    );
                    if trace {
                        eprintln!("js-rust: receiver diagnostic: {message}");
                    }
                    failure.get_or_insert(message);
                }
            });
        }
        failure.map_or(Ok(()), Err)
    }
}
