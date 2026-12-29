//! Standard RegExp identity and typed operations, backed by the Rust runtime.
use super::*;
use source_frontend::prelude::{SymbolId, get_source_file_of_node};

// Recognize capture-free groups without confusing assertions, escaped
// parentheses, character classes or nested Unicode-set classes with captures.
fn split_pattern_without_captures(pattern: &[u8], unicode_sets: bool) -> bool {
    let mut class_depth = 0usize;
    let mut group_depth = 0usize;
    let mut escaped = false;
    for (index, byte) in pattern.iter().copied().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
        } else if byte == b'[' && (class_depth == 0 || unicode_sets) {
            class_depth += 1;
        } else if byte == b']' && class_depth != 0 {
            class_depth -= 1;
        } else if class_depth == 0 && byte == b'(' {
            if pattern.get(index + 1) != Some(&b'?')
                || !matches!(
                    (pattern.get(index + 2), pattern.get(index + 3)),
                    (Some(b':' | b'=' | b'!'), _) | (Some(b'<'), Some(b'=' | b'!'))
                )
            {
                return false;
            }
            group_depth += 1;
        } else if class_depth == 0 && byte == b')' {
            let Some(depth) = group_depth.checked_sub(1) else {
                return false;
            };
            group_depth = depth;
        }
    }
    !escaped && class_depth == 0 && group_depth == 0
}

impl Lowerer<'_> {
    // TypeScript gives split() a string[] result even for alternatives with
    // nonparticipating captures. Preserve these slots through inferred bindings.
    pub(super) fn split_with_missing_captures(&mut self, source: Node) -> bool {
        if source.is_nil() || source.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let member = source.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || member.name().text() != "split"
            || source.arguments().is_empty()
        {
            return false;
        }
        let receiver = self.checker.get_type_at_location(member.expression());
        let separator = source.arguments().get(0);
        let pattern = self.checker.get_type_at_location(separator);
        self.checker
            .ty(receiver)
            .flags
            .intersects(TypeFlags::STRING_LIKE)
            && self.is_regex_type(pattern)
            && !self.regex_split_strings_only(separator)
    }

    // Use the compact string-only ABI when no group can be absent.
    pub(super) fn regex_split_strings_only(&mut self, node: Node) -> bool {
        self.regex_split_strings_only_inner(node, &mut std::collections::HashSet::new())
    }

    fn regex_split_strings_only_inner(
        &mut self,
        node: Node,
        seen: &mut std::collections::HashSet<u32>,
    ) -> bool {
        let mut node = primitives::primitive_source(node);
        while node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if symbol == 0 || !seen.insert(symbol) {
                return false;
            }
            let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
            if declaration.is_nil()
                || declaration.kind() != SyntaxKind::VariableDeclaration
                || declaration.initializer().is_nil()
                || (!declaration.parent().flags().intersects(NodeFlags::CONST)
                    && !never_reassigned(declaration))
            {
                return false;
            }
            node = primitives::primitive_source(declaration.initializer());
        }
        if node.kind() == SyntaxKind::ConditionalExpression {
            return self.regex_split_strings_only_inner(node.when_true(), &mut seen.clone())
                && self.regex_split_strings_only_inner(node.when_false(), seen);
        }
        if node.kind() != SyntaxKind::RegularExpressionLiteral {
            return false;
        }
        let text = node.text();
        let Some(end) = text.rfind('/').filter(|end| *end > 0) else {
            return false;
        };
        let pattern = &text.as_bytes()[1..end];
        // Unicode-set string disjunctions can contain class delimiters that
        // need a full v-mode parser. Keep the existing v-mode boundary.
        if !text[end + 1..].contains('v') && split_pattern_without_captures(pattern, false) {
            return true;
        }
        let outer = pattern.first() == Some(&b'(') && pattern.get(1) != Some(&b'?');
        let mut class = false;
        let mut escaped = false;
        let mut closed = false;
        for (i, byte) in pattern.iter().copied().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            if byte == b'\\' {
                escaped = true;
            } else if byte == b'[' && !class {
                class = true;
            } else if byte == b']' && class {
                class = false;
            } else if !class && byte == b'(' {
                if !outer || i != 0 {
                    return false;
                }
            } else if !class && byte == b')' {
                if !outer || i + 1 != pattern.len() || closed {
                    return false;
                }
                closed = true;
            }
        }
        !class && !escaped && (!outer || closed)
    }

    pub(super) fn regex_callable_type(&self, id: TypeId) -> Option<Type> {
        let symbol = self.checker.ty(id).symbol().0;
        if symbol == 0 {
            return None;
        }
        // Instantiated and indexed-access forms of `RegExp["test"]` can carry
        // a synthetic value_declaration sentinel in the checker. Its
        // declarations and parent symbol remain authoritative, while asking
        // the sentinel for its kind panics inside the checker port.
        self.primitive_symbol(symbol, "test", Some("RegExp"))
            .then(|| Type::Func {
                rest: false,
                params: vec![Type::Dyn],
                ret: Box::new(Type::Bool),
            })
    }

    fn regex_test_value(&mut self, node: Node, receiver: Expr) -> Result<Expr, String> {
        let symbol = self.symbol(node.name());
        if !self.primitive_symbol(symbol, "test", Some("RegExp")) {
            return Err(self.refuse(node, "RegExp.test extraction requires the standard member"));
        }
        self.ensure_exception_classes(node)?;
        let mut method =
            helpers::Helper::new("regexp_test", vec![Type::Dyn], Type::Bool, self.loc(node));
        let this = method.local("RegExp receiver", Type::Regex, false);
        method.declare(
            &this,
            Expr::DynCheck {
                value: Box::new(Expr::LibCall {
                    r#fn: "dyn.this".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: method.loc(),
                }),
                r#type: Type::Regex,
                loc: method.loc(),
            },
        );
        method.function.body.push(Stmt::Return {
            value: Some(Expr::RegexIntrinsic {
                method: "test".into(),
                receiver: Box::new(method.read(&this)),
                args: vec![Expr::ToString {
                    operand: Box::new(method.read(&method.param(0))),
                    r#type: Type::String,
                    loc: method.loc(),
                }],
                r#type: Type::Bool,
                loc: method.loc(),
            }),
            loc: method.loc(),
        });
        let ty = Type::Func {
            rest: false,
            params: vec![Type::Dyn],
            ret: Box::new(Type::Bool),
        };
        let value = Expr::Closure {
            fn_name: self.install_helper(method.function),
            captures: vec![],
            r#type: ty.clone(),
            loc: self.loc(node),
        };
        // Reading a prototype method evaluates the base, but does not bind it.
        // The capture-free method has one identity shared by all regex values.
        let mut read = helpers::Helper::new(
            "regexp_test_get",
            vec![Type::Regex],
            ty.clone(),
            self.loc(node),
        );
        read.function.body.push(Stmt::Return {
            value: Some(value),
            loc: read.loc(),
        });
        Ok(Expr::Call {
            callee: self.install_helper(read.function),
            args: vec![receiver],
            r#type: ty,
            loc: self.loc(node),
        })
    }

    pub(super) fn regex_symbol(&self, symbol: u32) -> bool {
        symbol != 0 && {
            let symbol = self.checker.sym(SymbolId(symbol));
            symbol.name.as_ref() == "RegExp"
                && symbol.declarations.iter().any(|n| {
                    !n.is_nil()
                        && source_file_info(get_source_file_of_node(*n))
                            .file_name
                            .ends_with("/lib.es5.d.ts")
                })
        }
    }
    pub(super) fn is_regex_type(&self, id: TypeId) -> bool {
        self.regex_symbol(self.checker.ty(id).symbol().0)
    }
    pub(super) fn regex_literal(&self, node: Node) -> Result<Expr, String> {
        let text = node.text();
        let end = text
            .rfind('/')
            .filter(|end| *end > 0)
            .ok_or_else(|| self.refuse(node, "invalid native regex literal"))?;
        let flags = &text[end + 1..];
        if !flags.chars().all(|f| "gimsuy".contains(f)) {
            return Err(self.refuse(node, "native regex literal flags are limited to gimsuy"));
        }
        Ok(Expr::RegexLit {
            pattern: text[1..end].into(),
            flags: flags.into(),
            r#type: Type::Regex,
            loc: self.loc(node),
        })
    }
    pub(super) fn regex_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if node.expression().kind() != SyntaxKind::Identifier {
            return Ok(None);
        }
        let symbol = self.symbol(node.expression());
        if !self.regex_symbol(symbol) {
            return Ok(None);
        }
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        if args.len() > 2 {
            return Err(self.refuse(node, "RegExp constructor arity is not ported"));
        }
        // RegExp(re) reuses re, whereas new RegExp(re) copies its source
        // and flags and starts with lastIndex zero. Evaluate the source once.
        let copy = args.first().is_some_and(|arg| {
            arg.kind() == SyntaxKind::RegularExpressionLiteral || self.ty(*arg) == Ok(Type::Regex)
        });
        // Neither argument is known to be text: an undefined one takes its
        // default and a RegExp pattern lends its source and flags.
        if args
            .iter()
            .any(|arg| matches!(self.ty(*arg), Ok(Type::Dyn | Type::Union { .. })))
            && !args
                .iter()
                .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
        {
            let values = args
                .iter()
                .map(|arg| {
                    let value = self.expression(*arg)?;
                    self.coerce(value, Type::Dyn, *arg)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let construct = node.kind() == SyntaxKind::NewExpression;
            return Ok(Some(Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: Expr::LibCall {
                        r#fn: "regex.requireGlobal".into(),
                        args: vec![],
                        r#type: Type::Void,
                        loc: self.loc(node),
                    },
                    loc: self.loc(node),
                }],
                result: Box::new(Expr::LibCall {
                    r#fn: if construct {
                        "regex.constructValues"
                    } else {
                        "regex.callValues"
                    }
                    .into(),
                    args: values,
                    r#type: Type::Regex,
                    loc: self.loc(node),
                }),
                r#type: Type::Regex,
                loc: self.loc(node),
            }));
        }
        let mut values = Vec::new();
        for i in 0..2 {
            if copy && i == 0 {
                values.push(self.expected_expression(args[0], Type::Regex)?);
                continue;
            }
            if copy
                && i == 1
                && (args.len() == 1
                    || (args[1].kind() == SyntaxKind::Identifier
                        && args[1].text() == "undefined"
                        && self.ty(args[1]) == Ok(Type::Undefined)))
            {
                break;
            }
            values.push(if let Some(arg) = args.get(i) {
                if arg.kind() == SyntaxKind::Identifier && arg.text() == "undefined" {
                    let unit = self.expression(*arg)?;
                    if unit.ty() != Type::Undefined {
                        return Err(self.refuse(*arg, "RegExp conversion is not ported"));
                    }
                    Expr::StrLit {
                        value: String::new(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    }
                } else if i == 1 && arg.kind() == SyntaxKind::ConditionalExpression {
                    let value = self.expression(*arg)?;
                    self.primitive_string_argument(
                        Some(value),
                        crate::string_builtins::Argument::Text(""),
                        *arg,
                    )?
                } else {
                    self.expected_expression(*arg, Type::String)?
                }
            } else {
                Expr::StrLit {
                    value: String::new(),
                    r#type: Type::String,
                    loc: self.loc(node),
                }
            });
        }
        Ok(Some(Expr::Sequence {
            stmts: vec![Stmt::Expression {
                expr: Expr::LibCall {
                    r#fn: "regex.requireGlobal".into(),
                    args: vec![],
                    r#type: Type::Void,
                    loc: self.loc(node),
                },
                loc: self.loc(node),
            }],
            result: Box::new(
                if copy && values.len() == 1 && node.kind() == SyntaxKind::CallExpression {
                    values.remove(0)
                } else {
                    Expr::LibCall {
                        r#fn: "regex.new".into(),
                        args: values,
                        r#type: Type::Regex,
                        loc: self.loc(node),
                    }
                },
            ),
            r#type: Type::Regex,
            loc: self.loc(node),
        }))
    }
    pub(super) fn regex_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || self.ty(member.expression()).ok() != Some(Type::Regex)
        {
            return Ok(None);
        }
        // `self.toString()` on a RegExp (Effect's Hash): `/source/flags`.
        if member.name().text() == "toString" && node.arguments().is_empty() {
            let mut stmts = Vec::new();
            let receiver = self.expression(member.expression())?;
            let receiver = self.update_temp(receiver, &mut stmts, member.expression());
            let loc = self.loc(node);
            let text = |value: &str| Expr::StrLit {
                value: value.into(),
                r#type: Type::String,
                loc: loc.clone(),
            };
            let part = |method: &str| Expr::RegexIntrinsic {
                method: method.into(),
                receiver: Box::new(receiver.clone()),
                args: vec![],
                r#type: Type::String,
                loc: loc.clone(),
            };
            let concat = |left: Expr, right: Expr| Expr::StrConcat {
                left: Box::new(left),
                right: Box::new(right),
                r#type: Type::String,
                loc: loc.clone(),
            };
            let value = concat(
                concat(concat(text("/"), part("source")), text("/")),
                part("flags"),
            );
            return Ok(Some(if stmts.is_empty() {
                value
            } else {
                Expr::Sequence {
                    stmts,
                    result: Box::new(value),
                    r#type: Type::String,
                    loc,
                }
            }));
        }
        if !matches!(member.name().text(), "test" | "exec") || node.arguments().len() != 1 {
            return Err(self.refuse(
                node,
                "RegExp.test/exec require one represented string argument",
            ));
        }
        let receiver_node = member.expression();
        let mut receiver = self.expression(receiver_node)?;
        if receiver.ty() != Type::Regex {
            // A hoisted `var` keeps an undefined-aware owning ABI even when
            // the checker exposes RegExp at this use site. Narrow the live
            // value here: calls before initialization fail at runtime, while
            // ordinary module calls after initialization retain the regex
            // identity and mutable lastIndex state.
            receiver = self.coerce(receiver, Type::Regex, receiver_node)?;
        }
        if receiver.ty() != Type::Regex {
            return Err(self.refuse(
                node,
                "RegExp receiver may be undefined; guard it before use",
            ));
        }
        let input = node.arguments().into_iter().next().unwrap();
        let arg = if parameter_abi::is_javascript(node) {
            // RegExpBuiltinExec observes ToString, including for an
            // out-of-bounds element at the end of a scanner's input.
            let value = self.condition_value(input)?;
            if value.ty() == Type::String {
                value
            } else {
                Expr::ToString {
                    operand: Box::new(self.coerce(value, Type::Dyn, input)?),
                    r#type: Type::String,
                    loc: self.loc(input),
                }
            }
        } else {
            self.expected_expression(input, Type::String)?
        };
        let result = if member.name().text() == "exec" {
            let array = self.regex_capture_array();
            self.intern_union(vec![array, Type::Null])
                .expect("regex result")
        } else {
            Type::Bool
        };
        Ok(Some(Expr::RegexIntrinsic {
            method: member.name().text().into(),
            receiver: Box::new(receiver),
            args: vec![arg],
            r#type: result,
            loc: self.loc(node),
        }))
    }
    pub(super) fn erased_regex_exec(&mut self, node: Node) -> bool {
        if node.is_nil()
            || !parameter_abi::is_javascript(node)
            || node.kind() != SyntaxKind::PropertyAccessExpression
            || node.name().text() != "exec"
        {
            return false;
        }
        let symbol = self.symbol(node.name());
        self.primitive_symbol(symbol, "exec", Some("RegExp"))
    }

    pub(super) fn regex_get(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if self.ty(node.expression()).ok() != Some(Type::Regex) {
            return Ok(None);
        }
        let method = node.name().text();
        let receiver_node = node.expression();
        let prototype_owner = if receiver_node.kind() == SyntaxKind::PropertyAccessExpression
            && receiver_node.name().text() == "prototype"
            && receiver_node.expression().kind() == SyntaxKind::Identifier
        {
            self.symbol(receiver_node.expression())
        } else {
            0
        };
        let standard_prototype = receiver_node.kind() == SyntaxKind::PropertyAccessExpression
            && receiver_node.name().text() == "prototype"
            && receiver_node.expression().kind() == SyntaxKind::Identifier
            && self.regex_symbol(prototype_owner);
        let mut receiver = if standard_prototype {
            // The prototype object is itself a RegExp instance. Materialize a
            // side-effect-free native representative so prototype method
            // extraction can preserve its standard identity without treating
            // the ambient RegExp constructor as a lexical binding.
            Expr::LibCall {
                r#fn: "regex.new".into(),
                args: vec![
                    Expr::StrLit {
                        value: "(?:)".into(),
                        r#type: Type::String,
                        loc: self.loc(receiver_node),
                    },
                    Expr::StrLit {
                        value: String::new(),
                        r#type: Type::String,
                        loc: self.loc(receiver_node),
                    },
                ],
                r#type: Type::Regex,
                loc: self.loc(receiver_node),
            }
        } else {
            self.expression(receiver_node)?
        };
        if receiver.ty() != Type::Regex {
            receiver = self.coerce(receiver, Type::Regex, receiver_node)?;
        }
        if receiver.ty() != Type::Regex {
            return Err(self.refuse(
                node,
                "RegExp receiver may be undefined; guard it before use",
            ));
        }
        if method == "test" {
            return self.regex_test_value(node, receiver).map(Some);
        }
        let symbol = self.symbol(node.name());
        if method == "exec" && self.primitive_symbol(symbol, "exec", Some("RegExp")) {
            let receiver = self.coerce(receiver, Type::Dyn, receiver_node)?;
            let key = Expr::StrLit {
                value: method.to_string(),
                r#type: Type::String,
                loc: self.loc(node.name()),
            };
            return Ok(Some(self.dynamic_get(node, receiver, key)));
        }
        if method == "constructor" {
            return Ok(Some(Expr::Sequence {
                stmts: vec![Stmt::Expression {
                    expr: receiver,
                    loc: self.loc(receiver_node),
                }],
                result: Box::new(Expr::LibCall {
                    r#fn: "regex.constructorValue".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                }),
                r#type: Type::Dyn,
                loc: self.loc(node),
            }));
        }
        let result = match method {
            "source" | "flags" => Type::String,
            "lastIndex" => Type::F64,
            _ if parameter_abi::is_javascript(node) => {
                let receiver = self.coerce(receiver, Type::Dyn, receiver_node)?;
                let key = Expr::StrLit {
                    value: method.into(),
                    r#type: Type::String,
                    loc: self.loc(node.name()),
                };
                return Ok(Some(self.dynamic_get(node, receiver, key)));
            }
            _ => return Err(self.refuse(node, "RegExp property is not ported")),
        };
        Ok(Some(Expr::RegexIntrinsic {
            method: method.into(),
            receiver: Box::new(receiver),
            args: vec![],
            r#type: result,
            loc: self.loc(node),
        }))
    }
    /// `xmlReplacer.lastIndex += n` (entities' encodeXML, used as a value):
    /// the receiver is evaluated once, `lastIndex` is read, combined with the
    /// right-hand side, written back, and the new index is the result.
    pub(super) fn regex_compound_assignment(
        &mut self,
        node: Node,
        op: &str,
    ) -> Result<Option<Expr>, String> {
        let member = primitives::primitive_source(node.left());
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || member.name().text() != "lastIndex"
            || self.ty(member.expression()).ok() != Some(Type::Regex)
        {
            return Ok(None);
        }
        let receiver_node = member.expression();
        let mut receiver = self.expression(receiver_node)?;
        if receiver.ty() != Type::Regex {
            receiver = self.coerce(receiver, Type::Regex, receiver_node)?;
        }
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let receiver = self.update_temp(receiver, &mut stmts, receiver_node);
        let old = Expr::RegexIntrinsic {
            method: "lastIndex".into(),
            receiver: Box::new(receiver.clone()),
            args: vec![],
            r#type: Type::F64,
            loc: loc.clone(),
        };
        let old = self.update_temp(old, &mut stmts, member);
        let right = self.primitive_operand(node.right())?;
        let right = self.compound_numeric_operand(right, node.right())?;
        let right = self.update_temp(right, &mut stmts, node.right());
        let value = self.numeric_binary(old, right, op, node)?;
        let value = self.coerce(value, Type::F64, node)?;
        let value = self.update_temp(value, &mut stmts, node);
        stmts.push(Stmt::Expression {
            expr: Expr::RegexIntrinsic {
                method: "setLastIndex".into(),
                receiver: Box::new(receiver),
                args: vec![value.clone()],
                r#type: Type::F64,
                loc: loc.clone(),
            },
            loc: loc.clone(),
        });
        Ok(Some(Expr::Sequence {
            stmts,
            result: Box::new(value),
            r#type: Type::F64,
            loc,
        }))
    }

    pub(super) fn regex_set(&mut self, node: Node) -> Result<Option<Stmt>, String> {
        let member = node.left();
        if self.ty(member.expression()).ok() != Some(Type::Regex) {
            return Ok(None);
        }
        if member.name().text() != "lastIndex" {
            if parameter_abi::is_javascript(node) {
                let receiver = self.expression(member.expression())?;
                let receiver = self.coerce(receiver, Type::Dyn, member.expression())?;
                let key = Expr::StrLit {
                    value: member.name().text().into(),
                    r#type: Type::String,
                    loc: self.loc(member.name()),
                };
                let value = self.expression(node.right())?;
                let value = self.coerce(value, Type::Dyn, node.right())?;
                return self
                    .checked_dynamic_property_set(node, receiver, key, value)
                    .map(Some);
            }
            return Err(self.refuse(node, "only numeric RegExp.lastIndex writes are ported"));
        }
        let receiver_node = member.expression();
        let mut receiver = self.expression(receiver_node)?;
        if receiver.ty() != Type::Regex {
            receiver = self.coerce(receiver, Type::Regex, receiver_node)?;
        }
        if receiver.ty() != Type::Regex {
            return Err(self.refuse(
                node,
                "RegExp receiver may be undefined; guard it before use",
            ));
        }
        let arg = self.expected_expression(node.right(), Type::F64)?;
        Ok(Some(Stmt::Expression {
            expr: Expr::RegexIntrinsic {
                method: "setLastIndex".into(),
                receiver: Box::new(receiver),
                args: vec![arg],
                r#type: Type::F64,
                loc: self.loc(node),
            },
            loc: self.loc(node),
        }))
    }
}

/// A `var`/`let` binding no expression in its file writes after its
/// declaration initializer (protobufjs's `var setCommentSplitRe = /.../`).
pub(super) fn never_reassigned(declaration: Node) -> bool {
    let name = declaration.name();
    if name.kind() != SyntaxKind::Identifier {
        return false;
    }
    let text = name.text().to_string();
    fn written(node: Node, text: &str) -> bool {
        let target = |operand: Node| {
            let operand = primitives::primitive_source(operand);
            operand.kind() == SyntaxKind::Identifier && operand.text() == text
        };
        let hit = match node.kind() {
            SyntaxKind::BinaryExpression => {
                matches!(
                    node.operator_token().kind(),
                    SyntaxKind::EqualsToken
                        | SyntaxKind::PlusEqualsToken
                        | SyntaxKind::BarBarEqualsToken
                        | SyntaxKind::AmpersandAmpersandEqualsToken
                        | SyntaxKind::QuestionQuestionEqualsToken
                ) && target(node.left())
            }
            SyntaxKind::PrefixUnaryExpression | SyntaxKind::PostfixUnaryExpression => {
                target(node.operand())
            }
            _ => false,
        };
        let mut found = hit;
        if !found {
            node.for_each_child(&mut |child| {
                found = found || written(child, text);
                found
            });
        }
        found
    }
    !written(get_source_file_of_node(declaration), &text)
}

#[cfg(test)]
mod tests {
    use super::split_pattern_without_captures;

    #[test]
    fn split_pattern_distinguishes_assertions_from_captures() {
        for pattern in [
            r",(?=\s*[a-zA-Z0-9_-]+=)",
            r"(?:a|(?=b)c)",
            r"(?<!x)(?:y)(?!z)",
            r"[()]+\(x\)",
        ] {
            assert!(
                split_pattern_without_captures(pattern.as_bytes(), false),
                "{pattern}"
            );
        }
        for pattern in [
            r"(a)",
            r"(?:a(b))",
            r"(?=(a))",
            r"(?<name>a)",
            r"(?:a",
            r"(?:a))",
        ] {
            assert!(
                !split_pattern_without_captures(pattern.as_bytes(), false),
                "{pattern}"
            );
        }
        assert!(split_pattern_without_captures(br"[[a-z]--[()]]", true));
        assert!(!split_pattern_without_captures(br"[[a-z]--[()]](x)", true));
    }
}
