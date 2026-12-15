//! Direct eval with a statically known, expression-only source. The parser
//! runs in the compiler. The binary receives ordinary IR and no parser.
//! Do not attach detached syntax to the type checker. Only resolve free
//! bindings at the original direct call, preserving its lexical environment.
use super::*;
use source_frontend::frontend::prelude::{
    FileText, ScriptKind, SourceFileParseOptions, parse_source_file,
};

fn literal_text(node: Node) -> Option<String> {
    let bytes = source_frontend::scanner_util::go_string_bytes(node.text());
    std::str::from_utf8(&bytes).ok().map(str::to_owned)
}

// The callback keeps detached syntax within the lifetime of the parser.
pub(super) fn with_expression<T>(
    text: String,
    lower: impl FnOnce(Node) -> T,
) -> Result<T, &'static str> {
    let parsed = parse_source_file(
        &SourceFileParseOptions {
            file_name: "eval.js".into(),
            ..Default::default()
        },
        FileText::new(text, true),
        ScriptKind::JS,
    );
    if !parsed.diagnostics.is_empty() || !parsed.js_diagnostics.is_empty() {
        return Err("eval source is not valid JavaScript");
    }
    let statements = parsed.root.statements().into_iter().collect::<Vec<_>>();
    let [statement] = statements.as_slice() else {
        return Err("eval requires one supported expression");
    };
    if statement.kind() != SyntaxKind::ExpressionStatement {
        return Err("eval declarations are not ported");
    }
    Ok(lower(statement.expression()))
}

impl Lowerer<'_> {
    // Fold only side-effect-free strings. Bound both the alias chain and the
    // expanded source so repeated concatenation cannot exhaust the build.
    fn eval_text(&mut self, node: Node, out: &mut String, budget: &mut usize) -> Option<()> {
        *budget = budget.checked_sub(1)?;
        let node = primitives::primitive_source(node);
        match node.kind() {
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => {
                let text = literal_text(node)?;
                if out.len().checked_add(text.len())? > 1024 * 1024 {
                    return None;
                }
                out.push_str(&text);
                Some(())
            }
            SyntaxKind::BinaryExpression
                if node.operator_token().kind() == SyntaxKind::PlusToken =>
            {
                self.eval_text(node.left(), out, budget)?;
                self.eval_text(node.right(), out, budget)
            }
            SyntaxKind::Identifier => {
                let id = self.symbol(node);
                if id == 0 {
                    return None;
                }
                let decl = self
                    .checker
                    .sym(source_frontend::prelude::SymbolId(id))
                    .value_declaration;
                if decl.is_nil()
                    || decl.kind() != SyntaxKind::VariableDeclaration
                    || !decl.parent().flags().intersects(NodeFlags::CONST)
                    || decl.parent().parent().kind() != SyntaxKind::VariableStatement
                    || decl.initializer().is_nil()
                    || decl.end() > node.pos()
                {
                    return None;
                }
                // Stay in the same statement list. A nested function may
                // execute before the outer const is initialized.
                let scope = decl.parent().parent().parent();
                let mut parent = node.parent();
                while !parent.is_nil() && parent != scope {
                    if matches!(
                        parent.kind(),
                        SyntaxKind::Block
                            | SyntaxKind::SourceFile
                            | SyntaxKind::ArrowFunction
                            | SyntaxKind::FunctionExpression
                            | SyntaxKind::FunctionDeclaration
                    ) {
                        return None;
                    }
                    parent = parent.parent();
                }
                if parent.is_nil() {
                    return None;
                }
                self.eval_text(decl.initializer(), out, budget)
            }
            _ => None,
        }
    }

    pub(super) fn direct_eval(&mut self, site: Node) -> Result<Option<Expr>, String> {
        let callee = primitives::primitive_source(site.expression());
        if callee.kind() != SyntaxKind::Identifier
            || callee.text() != "eval"
            || site.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
        {
            return Ok(None);
        }
        let symbol = self.symbol(callee);
        if !self.primitive_symbol(symbol, "eval", None) {
            return Ok(None);
        }
        let args = site.arguments().into_iter().collect::<Vec<_>>();
        let [source] = args.as_slice() else {
            return Ok(None);
        };
        let mut text = String::new();
        if self.eval_text(*source, &mut text, &mut 512).is_none() {
            return Err(self.refuse(site, "eval source must be known at build time"));
        }
        let value = with_expression(text, |expr| self.eval_expression(expr, site))
            .map_err(|message| self.refuse(site, message))??;
        self.coerce(value, Type::Dyn, site).map(Some)
    }

    fn eval_expression(&mut self, expr: Node, site: Node) -> Result<Expr, String> {
        let loc = self.loc(site);
        let unsupported = "unsupported expression in static eval";
        match expr.kind() {
            SyntaxKind::ParenthesizedExpression => self.eval_expression(expr.expression(), site),
            SyntaxKind::Identifier => {
                let name = expr.text();
                let symbol =
                    self.checker
                        .resolve_name(site, name, SymbolFlags::VALUE, None, true, false);
                if symbol.0 == 0 || matches!(name, "arguments" | "eval") {
                    return Err(self.refuse(site, "unresolved lexical name in static eval"));
                }
                let declaration = self.checker.sym(symbol).value_declaration;
                // No new live ranges, implicit arguments, or reads before
                // initialization. Function parameters are already bound.
                if declaration.is_nil()
                    || !matches!(
                        declaration.kind(),
                        SyntaxKind::Parameter | SyntaxKind::VariableDeclaration
                    )
                    || get_source_file_of_node(declaration) != get_source_file_of_node(site)
                    || declaration.end() > site.pos()
                {
                    return Err(self.refuse(site, "static eval requires an initialized local"));
                }
                let local = self.resolve_binding(symbol.0, site)?;
                if !matches!(
                    local.r#type,
                    Type::F64 | Type::String | Type::Bool | Type::Dyn
                ) {
                    return Err(self.refuse(site, "static eval requires scalar operands"));
                }
                Ok(self.construction_read(&local, site))
            }
            SyntaxKind::NumericLiteral => Ok(numeric_binary::literal(expr, loc)),
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => {
                let value = literal_text(expr)
                    .ok_or_else(|| self.refuse(site, "unrepresentable eval string"))?;
                Ok(Expr::StrLit {
                    value,
                    r#type: Type::String,
                    loc,
                })
            }
            SyntaxKind::NullKeyword => Ok(Expr::UnitLit {
                unit: "null",
                r#type: Type::Null,
                loc,
            }),
            SyntaxKind::TrueKeyword | SyntaxKind::FalseKeyword => Ok(Expr::BoolLit {
                value: expr.kind() == SyntaxKind::TrueKeyword,
                r#type: Type::Bool,
                loc,
            }),
            SyntaxKind::PrefixUnaryExpression => {
                let op = match expr.operator() {
                    SyntaxKind::MinusToken => "-",
                    SyntaxKind::PlusToken => "+",
                    SyntaxKind::TildeToken => "~",
                    SyntaxKind::ExclamationToken => "!",
                    _ => return Err(self.refuse(site, unsupported)),
                };
                let raw = self.eval_expression(expr.operand(), site)?;
                let (operand, ty) = if op == "!" {
                    (self.condition(raw, site)?, Type::Bool)
                } else if raw.ty() == Type::F64 {
                    if op == "+" {
                        return Ok(raw);
                    }
                    (raw, Type::F64)
                } else {
                    return Err(self.refuse(site, "static eval unary arithmetic requires a number"));
                };
                Ok(Expr::Unary {
                    op: op.into(),
                    operand: Box::new(operand),
                    r#type: ty,
                    loc,
                })
            }
            SyntaxKind::BinaryExpression => {
                let op = numeric_binary::numeric_operator(expr.operator_token().kind())
                    .ok_or_else(|| self.refuse(site, unsupported))?;
                let left = self.eval_expression(expr.left(), site)?;
                let right = self.eval_expression(expr.right(), site)?;
                if left.ty() == Type::F64 && right.ty() == Type::F64 {
                    Ok(Expr::Bin {
                        op: op.into(),
                        left: Box::new(left),
                        right: Box::new(right),
                        r#type: Type::F64,
                        loc,
                    })
                } else if op == "+" && left.ty() == Type::String && right.ty() == Type::String {
                    Ok(self.string_concat(left, right, site))
                } else {
                    self.numeric_binary_at(left, right, op, site, [site; 2])
                }
            }
            _ => Err(self.refuse(site, unsupported)),
        }
    }
}
