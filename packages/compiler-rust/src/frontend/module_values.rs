//! CommonJS modules read as values: the members of `module` besides `exports`,
//! `require` itself, `require.main`, `require.cache` and `require.resolve`.
//! Programs that read none of them keep modules as plain export cells.
use super::*;

/// How a program observes its CommonJS modules.
#[derive(Clone, Copy, Default)]
pub(super) struct Observed {
    /// Some module or `require` is read as a value.
    pub(super) records: bool,
    /// Exports are reachable without a static `require`, so none can be pruned.
    pub(super) exports: bool,
    /// A `require` function can receive a request computed at run time.
    pub(super) loads: bool,
    /// A `require` that throws can run again.
    pub(super) retries: bool,
}

/// Whether the value of `node` is only tested, never kept.
fn only_tested(node: Node) -> bool {
    let mut node = node;
    let mut parent = node.parent();
    while parent.kind() == SyntaxKind::ParenthesizedExpression {
        node = parent;
        parent = parent.parent();
    }
    match parent.kind() {
        SyntaxKind::TypeOfExpression => true,
        SyntaxKind::PrefixUnaryExpression => {
            parent.operator() == SyntaxKind::ExclamationToken
        }
        SyntaxKind::IfStatement | SyntaxKind::ConditionalExpression => {
            let condition = if parent.kind() == SyntaxKind::IfStatement {
                parent.expression()
            } else {
                parent.condition()
            };
            condition == node
        }
        SyntaxKind::BinaryExpression => match parent.operator_token().kind() {
            SyntaxKind::AmpersandAmpersandToken => parent.left() == node || only_tested(parent),
            SyntaxKind::BarBarToken => only_tested(parent),
            SyntaxKind::EqualsEqualsToken
            | SyntaxKind::EqualsEqualsEqualsToken
            | SyntaxKind::ExclamationEqualsToken
            | SyntaxKind::ExclamationEqualsEqualsToken => true,
            _ => false,
        },
        _ => false,
    }
}

/// Whether an identifier reads a value, rather than naming a declaration, a
/// property or a label.
fn reads_value(node: Node) -> bool {
    let parent = node.parent();
    match parent.kind() {
        SyntaxKind::PropertyAccessExpression => parent.expression() == node,
        SyntaxKind::PropertyAssignment => parent.initializer() == node,
        SyntaxKind::VariableDeclaration
        | SyntaxKind::Parameter
        | SyntaxKind::BindingElement
        | SyntaxKind::PropertyDeclaration => parent.initializer() == node,
        SyntaxKind::FunctionDeclaration
        | SyntaxKind::FunctionExpression
        | SyntaxKind::ClassDeclaration
        | SyntaxKind::ClassExpression
        | SyntaxKind::MethodDeclaration
        | SyntaxKind::GetAccessor
        | SyntaxKind::SetAccessor
        | SyntaxKind::LabeledStatement
        | SyntaxKind::BreakStatement
        | SyntaxKind::ContinueStatement => false,
        _ => true,
    }
}

impl Observed {
    pub(super) fn of(checker: &mut Checker, files: &[Node]) -> Self {
        let mut observed = Self::default();
        for file in files {
            if commonjs::is_module(*file) {
                observed.scan(checker, *file);
            }
        }
        observed.loads &= observed.records;
        observed
    }

    fn scan(&mut self, checker: &mut Checker, node: Node) {
        if node.kind() == SyntaxKind::PropertyAccessExpression && node.name().text() == "require" {
            self.loads = true;
        }
        if node.kind() == SyntaxKind::Identifier
            && matches!(node.text(), "module" | "require")
            && reads_value(node)
            && commonjs::ambient(checker, node)
        {
            self.reference(node);
        }
        node.for_each_child(&mut |child| {
            self.scan(checker, child);
            false
        });
    }

    fn reference(&mut self, node: Node) {
        let parent = node.parent();
        let require = node.text() == "require";
        if require && parent.kind() == SyntaxKind::CallExpression && parent.expression() == node {
            self.retries |= commonjs::function_local(parent) || modules::caught_by_enclosing_try(parent);
            return;
        }
        if only_tested(node) {
            // `require.main === module` compares the module itself.
            self.records |= !require
                && parent.kind() == SyntaxKind::BinaryExpression
                && [parent.left(), parent.right()].into_iter().any(|side| {
                    side.kind() == SyntaxKind::PropertyAccessExpression
                        && side.name().text() == "main"
                });
            return;
        }
        if parent.kind() == SyntaxKind::PropertyAccessExpression {
            let member = parent.name().text();
            if require {
                self.records = true;
                self.exports |= match member.as_ref() {
                    "resolve" | "extensions" => false,
                    "main" => {
                        !only_tested(parent)
                            && !(parent.parent().kind() == SyntaxKind::PropertyAccessExpression
                                && parent.parent().name().text() == "filename")
                    }
                    _ => true,
                };
            } else if member != "exports" {
                self.records |= matches!(
                    member.as_ref(),
                    "id" | "path"
                        | "filename"
                        | "loaded"
                        | "children"
                        | "paths"
                        | "parent"
                        | "isPreloading"
                        | "require"
                        | "constructor"
                        | "load"
                        | "_compile"
                );
                self.exports |=
                    member == "children" || (member == "parent" && !only_tested(parent));
            }
            return;
        }
        if parent.kind() == SyntaxKind::ElementAccessExpression
            && parent.expression() == node
            && parent.argument_expression().kind() == SyntaxKind::StringLiteral
            && parent.argument_expression().text() == "exports"
        {
            return;
        }
        self.records = true;
        if require {
            self.exports = true;
            self.loads = true;
        }
    }
}

/// The builtin modules named by `x.require("name")` calls.
fn required_builtins(files: &[Node]) -> Vec<&'static str> {
    fn visit(node: Node, found: &mut Vec<&'static str>) {
        if node.kind() == SyntaxKind::CallExpression
            && node.expression().kind() == SyntaxKind::PropertyAccessExpression
            && node.expression().name().text() == "require"
            && let Some(request) = node.arguments().into_iter().next()
            && request.kind() == SyntaxKind::StringLiteral
            && let Some(module) = builtins::module(request.text())
        {
            found.push(module);
        }
        node.for_each_child(&mut |child| {
            visit(child, found);
            false
        });
    }
    let mut found = Vec::new();
    for file in files {
        visit(*file, &mut found);
    }
    found
}

impl Lowerer<'_> {
    fn module_intrinsic(&self, name: &str, args: Vec<Expr>, r#type: Type, node: Node) -> Expr {
        Expr::Intrinsic {
            name: name.into(),
            args,
            r#type,
            loc: self.loc(node),
        }
    }

    fn module_number(&self, value: f64, node: Node) -> Expr {
        Expr::NumLit {
            value,
            spelling: None,
            r#type: Type::F64,
            loc: self.loc(node),
        }
    }

    fn module_text(&self, value: &str, node: Node) -> Expr {
        Expr::StrLit {
            value: value.into(),
            r#type: Type::String,
            loc: self.loc(node),
        }
    }

    /// `call` runs the module at `index` unless it already ran. Record which
    /// module asks for it.
    pub(super) fn module_requested(
        &self,
        index: usize,
        parent: Expr,
        call: Expr,
        node: Node,
    ) -> Expr {
        let loc = self.loc(node);
        let r#type = call.ty();
        let restart = self.module_intrinsic(
            "module.request",
            vec![parent, self.module_number(index as f64, node)],
            Type::Bool,
            node,
        );
        Expr::Sequence {
            stmts: vec![Stmt::If {
                cond: restart,
                then: vec![self.commonjs_restart(index, node)],
                else_: None,
                loc: loc.clone(),
            }],
            result: Box::new(call),
            r#type,
            loc,
        }
    }

    pub(super) fn module_register(
        &self,
        index: usize,
        module: Expr,
        file: &str,
        node: Node,
    ) -> Stmt {
        let entry = file == self.entry_file;
        Stmt::Expression {
            expr: self.module_intrinsic(
                "module.register",
                vec![
                    self.module_number(index as f64, node),
                    Expr::DynFrom {
                        value: Box::new(module),
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    },
                    self.module_text(file, node),
                    Expr::BoolLit {
                        value: entry,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    },
                ],
                Type::Void,
                node,
            ),
            loc: self.loc(node),
        }
    }

    /// Empty the bindings a previous run of the module left.
    pub(super) fn module_reset(&self, index: usize, node: Node) -> Stmt {
        Stmt::Expression {
            expr: self.module_intrinsic(
                "module.reset",
                vec![self.module_number(index as f64, node)],
                Type::Void,
                node,
            ),
            loc: self.loc(node),
        }
    }

    pub(super) fn module_finish(&self, index: usize, completed: bool, node: Node) -> Stmt {
        Stmt::Expression {
            expr: self.module_intrinsic(
                "module.finish",
                vec![
                    self.module_number(index as f64, node),
                    Expr::BoolLit {
                        value: completed,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    },
                ],
                Type::Void,
                node,
            ),
            loc: self.loc(node),
        }
    }

    /// The first statement of a program that observes its modules: name their
    /// files and, when `require` can receive a computed request, the function
    /// that loads one of them or a builtin module.
    pub(super) fn module_link(&mut self, plan_files: &[Node]) -> Result<Option<Stmt>, String> {
        let observed = self.commonjs_observed();
        let Some(first) = plan_files.first().copied().filter(|_| observed.records) else {
            return Ok(None);
        };
        let previous = std::mem::replace(
            &mut self.file,
            source_file_info(first).file_name.to_string(),
        );
        let result = self.module_link_statement(first, plan_files, observed.loads);
        self.file = previous;
        result.map(Some)
    }

    fn module_link_statement(
        &mut self,
        node: Node,
        plan_files: &[Node],
        loads: bool,
    ) -> Result<Stmt, String> {
        self.ensure_exception_classes(node)?;
        let files = self.commonjs_paths();
        let load = if loads {
            let load = self.module_loader(node, plan_files, &files)?;
            self.coerce(load, Type::Dyn, node)?
        } else {
            Expr::DynFrom {
                value: Box::new(Expr::UnitLit {
                    unit: "undefined",
                    r#type: Type::Undefined,
                    loc: self.loc(node),
                }),
                r#type: Type::Dyn,
                loc: self.loc(node),
            }
        };
        Ok(Stmt::Expression {
            expr: self.module_intrinsic(
                "module.link",
                vec![self.module_text(&files.join("\n"), node), load],
                Type::Void,
                node,
            ),
            loc: self.loc(node),
        })
    }

    /// `(target, parent) => exports` over the builtin modules and the files of
    /// the program.
    fn module_loader(
        &mut self,
        node: Node,
        plan_files: &[Node],
        files: &[String],
    ) -> Result<Expr, String> {
        let loc = self.loc(node);
        let mut helper = helpers::Helper::new(
            "native_module_load_named",
            vec![Type::String, Type::F64],
            Type::Dyn,
            loc.clone(),
        );
        let target = helper.read(&helper.param(0));
        let parent = helper.read(&helper.param(1));
        let mut builtin = self
            .native_require_calls
            .values()
            .copied()
            .chain(required_builtins(plan_files))
            .collect::<Vec<_>>();
        builtin.sort_unstable();
        builtin.dedup();
        let mut targets = Vec::new();
        for module in builtin {
            let value = self.native_module_namespace_value(node, module)?;
            let value = self.coerce(value, Type::Dyn, node)?;
            if !module.starts_with("node:") {
                targets.push((format!("node:{module}"), value.clone()));
            }
            targets.push((module.to_string(), value));
        }
        for (index, file) in files.iter().enumerate() {
            let call = self.commonjs_call_unrecorded(index, node);
            targets.push((
                file.clone(),
                self.module_requested(index, parent.clone(), call, node),
            ));
        }
        for (name, value) in targets {
            helper.function.body.push(Stmt::If {
                cond: Expr::StrEq {
                    left: Box::new(target.clone()),
                    right: Box::new(self.module_text(&name, node)),
                    negated: false,
                    r#type: Type::Bool,
                    loc: loc.clone(),
                },
                then: vec![Stmt::Return {
                    value: Some(value),
                    loc: loc.clone(),
                }],
                else_: None,
                loc: loc.clone(),
            });
        }
        let reason = self.module_text("require of ", node);
        let reason = self.string_concat(reason, target, node);
        let outside = self.module_text(", which is outside the compiled program,", node);
        let reason = self.string_concat(reason, outside, node);
        helper.function.body.push(Stmt::Return {
            value: Some(Expr::LibCall {
                r#fn: "dyn.unportedConstruct".into(),
                args: vec![Expr::DynFrom {
                    value: Box::new(reason),
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }],
                r#type: Type::Dyn,
                loc: loc.clone(),
            }),
            loc: loc.clone(),
        });
        Ok(Expr::Closure {
            fn_name: self.install_helper(helper.function),
            captures: vec![],
            r#type: Type::Func {
                rest: false,
                params: vec![Type::String, Type::F64],
                ret: Box::new(Type::Dyn),
            },
            loc,
        })
    }

    /// `require`, `require.resolve("./file")`, `require.main` and the members
    /// of `module` besides `exports`.
    pub(super) fn module_value(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if !self.commonjs_observed().records {
            return Ok(None);
        }
        match node.kind() {
            SyntaxKind::Identifier if self.commonjs_require_reference(node) => {
                self.ensure_exception_classes(node)?;
                let file = self.file.clone();
                Ok(Some(self.module_intrinsic(
                    "module.require",
                    vec![self.module_text(&file, node)],
                    Type::Dyn,
                    node,
                )))
            }
            SyntaxKind::PropertyAccessExpression => {
                let owner = node.expression();
                if node.name().text() == "main" && self.commonjs_require_reference(owner) {
                    return Ok(Some(self.module_intrinsic(
                        "module.main",
                        vec![],
                        Type::Dyn,
                        node,
                    )));
                }
                if node.name().text() == "exports" || owner.kind() != SyntaxKind::Identifier {
                    return Ok(None);
                }
                if owner.text() != "module" || self.commonjs_binding(owner).is_none() {
                    return Ok(None);
                }
                let module = self.expression(owner)?;
                let module = self.coerce(module, Type::Dyn, owner)?;
                let key = self.module_text(node.name().text(), node);
                let value = self.dynamic_get(node, module, key);
                let target = self.ty(node).unwrap_or(Type::Dyn);
                if matches!(target, Type::String | Type::Bool) {
                    return self.coerce(value, target, node).map(Some);
                }
                Ok(Some(value))
            }
            SyntaxKind::CallExpression => {
                let callee = node.expression();
                let arguments = node.arguments().into_iter().collect::<Vec<_>>();
                let [request] = arguments.as_slice() else {
                    return Ok(None);
                };
                if callee.kind() != SyntaxKind::PropertyAccessExpression
                    || callee.name().text() != "resolve"
                    || !self.commonjs_require_reference(callee.expression())
                    || !matches!(
                        request.kind(),
                        SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
                    )
                {
                    return Ok(None);
                }
                let name = request.text().to_string();
                if name.starts_with('.')
                    && let Some(path) =
                        crate::project::resolve_runtime_module(&self.file.clone(), &name, "")
                {
                    // The source may be gone when the program runs.
                    let path = path.replace('\\', "/");
                    if self.commonjs_file_index(&path).is_some() {
                        return Ok(Some(self.module_text(&path, node)));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}
