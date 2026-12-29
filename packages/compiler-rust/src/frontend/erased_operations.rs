//! JavaScript operations whose typed lowering has no representation for one of
//! their operands: a call through a value the checker sees as a union, a
//! callback with more parameters than its contract, a property of a builtin
//! object that has no typed reader.
//!
//! The same operation on erased operands means the same thing in JavaScript,
//! so it runs there. The runtime then performs it, or reports what is not
//! ported when the program reaches it. Declared TypeScript keeps the refusal.
use super::*;

/// The span a refusal names.
fn refused_span(error: &str) -> Option<(i32, i32)> {
    let text = error.lines().next()?.strip_prefix("JSRN1001: ")?;
    text.match_indices("..").find_map(|(at, _)| {
        let before = &text[..at];
        let digits = before.len() - before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || !before[..at - digits].ends_with(':') {
            return None;
        }
        let after = &text[at + 2..];
        let end = after.find(|c: char| !c.is_ascii_digit())?;
        if !after[end..].starts_with(": ") {
            return None;
        }
        Some((
            before[at - digits..].parse().ok()?,
            after[..end].parse().ok()?,
        ))
    })
}

fn operation(node: Node) -> bool {
    match node.kind() {
        SyntaxKind::CallExpression
        | SyntaxKind::NewExpression
        | SyntaxKind::PropertyAccessExpression
        | SyntaxKind::ElementAccessExpression
        | SyntaxKind::DeleteExpression
        | SyntaxKind::PrefixUnaryExpression
        | SyntaxKind::PostfixUnaryExpression => true,
        SyntaxKind::BinaryExpression => {
            node.operator_token().kind() == SyntaxKind::EqualsToken
                || updates::compound_operator(node.operator_token().kind()).is_some()
        }
        _ => false,
    }
}

/// Whether `target` is the reference that `node` writes or deletes.
fn writes(node: Node, target: Node) -> bool {
    let reference = match node.kind() {
        SyntaxKind::BinaryExpression => node.left(),
        SyntaxKind::PrefixUnaryExpression | SyntaxKind::PostfixUnaryExpression => node.operand(),
        SyntaxKind::DeleteExpression => node.expression(),
        _ => return false,
    };
    operation(node) && reference == target
}

/// Whether `node` is the `super.name` or `super[key]` of a call. Its receiver
/// is not the object it is read from, so the call performs the read.
fn super_callee(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
    ) && node.expression().kind() == SyntaxKind::SuperKeyword
        && node.parent().kind() == SyntaxKind::CallExpression
        && node.parent().expression() == node
}

/// Whether `node` is the innermost operation around the refused span. A
/// refusal inside a nested function belongs to that function's statements.
fn refused_operation(node: Node, (from, to): (i32, i32)) -> bool {
    let holds = |node: Node| node.pos() <= from && to <= node.end();
    if !holds(node) {
        return false;
    }
    let mut current = node;
    let mut innermost = node;
    loop {
        let mut next = None;
        current.for_each_child(&mut |child| {
            if next.is_none() && holds(child) {
                next = Some(child);
            }
            next.is_some()
        });
        let Some(child) = next else { break };
        let whole = child.pos() == from && child.end() == to;
        if whole && writes(current, child) {
            break;
        }
        if operation(child) && !super_callee(child) {
            innermost = child;
        } else if !whole
            && matches!(
                child.kind(),
                SyntaxKind::ArrowFunction
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::FunctionDeclaration
                    | SyntaxKind::MethodDeclaration
                    | SyntaxKind::GetAccessor
                    | SyntaxKind::SetAccessor
                    | SyntaxKind::Constructor
                    | SyntaxKind::ClassExpression
                    | SyntaxKind::ClassDeclaration
            )
        {
            return false;
        }
        if whole {
            break;
        }
        current = child;
    }
    innermost == node
}

impl Lowerer<'_> {
    /// Retries a refused JavaScript operation on erased operands.
    pub(super) fn erased_fallback(&mut self, node: Node, error: String) -> Result<Expr, String> {
        if !parameter_abi::is_javascript(node)
            || !operation(node)
            || super_callee(node)
            // The binding exists once its declaration has been lowered.
            || error.contains("unlowered binding")
            || self.erased_operations.borrow().get(&node) == Some(&false)
            || !refused_span(&error).is_some_and(|span| refused_operation(node, span))
        {
            return Err(error);
        }
        let result = self.erased_operation(node);
        let erased = matches!(result, Ok(Some(_)));
        if std::env::var_os("JS_RUST_TRACE_ERASED").is_some() {
            eprintln!(
                "js-rust: erased={erased} {:?} at {}:{}..{} after {error} {}",
                node.kind(),
                self.file,
                node.pos(),
                node.end(),
                result.as_ref().err().map_or("", |error| error.as_str()),
            );
        }
        self.erased_operations.borrow_mut().insert(node, erased);
        match result {
            Ok(Some(value)) => Ok(value),
            Ok(None) | Err(_) => Err(error),
        }
    }

    /// The operand as an erased value.
    fn erased_operand(&mut self, node: Node) -> Result<Expr, String> {
        let value = self.expression(node)?;
        let value = if self.namespace_capsule(&value.ty()) {
            self.namespace_erased_value(value.ty(), node)?
                .unwrap_or(value)
        } else {
            self.live_member_receiver(node, value)
        };
        self.materialize_erased_symbol_methods(&value.ty())?;
        self.coerce(value, Type::Dyn, node)
    }

    /// The object and the key of a member that can be read, written or called
    /// on an erased object.
    fn erased_reference(&mut self, member: Node) -> Result<Option<(Expr, Expr)>, String> {
        let access = matches!(
            member.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        );
        if !access
            || member.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            || member.expression().kind() == SyntaxKind::SuperKeyword
            || member.kind() == SyntaxKind::PropertyAccessExpression
                && member.name().kind() == SyntaxKind::PrivateIdentifier
        {
            return Ok(None);
        }
        let object = self.erased_operand(member.expression())?;
        let key = self.erased_key(member)?;
        Ok(Some((object, key)))
    }

    /// `super.name` or `super[key]` in an instance member.
    fn erased_super_member(&mut self, member: Node) -> Result<Option<Expr>, String> {
        let access = matches!(
            member.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        );
        if !access
            || member.expression().kind() != SyntaxKind::SuperKeyword
            || member.kind() == SyntaxKind::PropertyAccessExpression
                && member.name().kind() == SyntaxKind::PrivateIdentifier
        {
            return Ok(None);
        }
        let Some(Type::Object { class_name }) = self
            .instance_this
            .as_ref()
            .map(|local| local.r#type.clone())
        else {
            return Ok(None);
        };
        let Some(index) = self.classes.definition_index_for_name(&class_name) else {
            return Ok(None);
        };
        let key = if member.kind() == SyntaxKind::PropertyAccessExpression {
            Expr::StrLit {
                value: member.name().text().to_string(),
                r#type: Type::String,
                loc: self.loc(member),
            }
        } else {
            self.property_key_expression(member.argument_expression())?
        };
        self.super_member(index, member.expression(), key).map(Some)
    }

    fn erased_key(&mut self, member: Node) -> Result<Expr, String> {
        let literal = if member.kind() == SyntaxKind::PropertyAccessExpression {
            Some(member.name().text().to_string())
        } else {
            self.literal_property_key(member.argument_expression())
        };
        match literal {
            Some(value) => Ok(Expr::StrLit {
                value,
                r#type: Type::String,
                loc: self.loc(member),
            }),
            None => {
                let value = self.expression(member.argument_expression())?;
                self.coerce(value, Type::Dyn, member.argument_expression())
            }
        }
    }

    pub(super) fn erased_arguments(&mut self, node: Node) -> Result<Expr, String> {
        let list = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if arguments
            .iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return self.array_spread_elements(node, arguments, list);
        }
        Ok(Expr::ArrayLit {
            elems: self.dynamic_call_arguments(node)?,
            r#type: list,
            loc: self.loc(node),
        })
    }

    pub(super) fn erased_operation(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let loc = self.loc(node);
        if node.flags().intersects(NodeFlags::OPTIONAL_CHAIN) {
            return Ok(None);
        }
        let library = |name: &str, args: Vec<Expr>| Expr::LibCall {
            r#fn: name.into(),
            args,
            r#type: Type::Dyn,
            loc: loc.clone(),
        };
        let sequence = |stmts: Vec<Stmt>, result: Expr| Expr::Sequence {
            stmts,
            r#type: result.ty(),
            result: Box::new(result),
            loc: loc.clone(),
        };
        match node.kind() {
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
                if node.expression().kind() == SyntaxKind::SuperKeyword =>
            {
                self.erased_super_member(node)
            }
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression => Ok(self
                .erased_reference(node)?
                .map(|(object, key)| self.dynamic_get(node, object, key))),
            SyntaxKind::CallExpression => {
                let callee = primitives::primitive_source(node.expression());
                if matches!(
                    callee.kind(),
                    SyntaxKind::SuperKeyword | SyntaxKind::ImportKeyword
                ) || callee.kind() == SyntaxKind::Identifier && callee.text() == "require"
                {
                    return Ok(None);
                }
                let spread = node
                    .arguments()
                    .into_iter()
                    .any(|argument| argument.kind() == SyntaxKind::SpreadElement);
                if !matches!(
                    callee.kind(),
                    SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
                ) {
                    let callee_name = destructuring::spelled(callee);
                    let callee = self.erased_operand(callee)?;
                    if spread {
                        let mut stmts = Vec::new();
                        let callee = self.update_temp(callee, &mut stmts, node.expression());
                        let args = self.erased_arguments(node)?;
                        return Ok(Some(sequence(
                            stmts,
                            library("dyn.callSpread", vec![callee, args]),
                        )));
                    }
                    return Ok(Some(Expr::DynCall {
                        callee: Box::new(callee),
                        callee_name,
                        args: self.dynamic_call_arguments(node)?,
                        r#type: Type::Dyn,
                        loc,
                    }));
                }
                if let Some(method) = self.erased_super_member(callee)? {
                    let receiver = self.this_expression(callee.expression())?;
                    let receiver = self.coerce(receiver, Type::Dyn, callee.expression())?;
                    let args = self.erased_arguments(node)?;
                    return Ok(Some(library(
                        "dyn.callWithThisSpread",
                        vec![method, receiver, args],
                    )));
                }
                let Some((object, key)) = self.erased_reference(callee)? else {
                    return Ok(None);
                };
                if let Expr::StrLit { value: method, .. } = &key
                    && !spread
                {
                    let method = method.clone();
                    return Ok(Some(Expr::DynInvoke {
                        recv: Box::new(object),
                        callee_name: destructuring::spelled(callee),
                        method,
                        optional: false,
                        args: self.dynamic_call_arguments(node)?,
                        r#type: Type::Dyn,
                        loc,
                    }));
                }
                let mut stmts = Vec::new();
                let object = self.update_temp(object, &mut stmts, callee.expression());
                if key.ty() == Type::String {
                    let args = self.erased_arguments(node)?;
                    return Ok(Some(sequence(
                        stmts,
                        library("dyn.invokeSpread", vec![object, key, args]),
                    )));
                }
                let method = self.dynamic_get(callee, object.clone(), key);
                let method = self.update_temp(method, &mut stmts, callee);
                let args = self.erased_arguments(node)?;
                Ok(Some(sequence(
                    stmts,
                    library("dyn.callWithThisSpread", vec![method, object, args]),
                )))
            }
            SyntaxKind::NewExpression => {
                self.class_list_constructor(node)?;
                let mut stmts = Vec::new();
                let constructor = self.erased_operand(node.expression())?;
                let name = Expr::StrLit {
                    value: destructuring::spelled(node.expression()),
                    r#type: Type::String,
                    loc: loc.clone(),
                };
                let constructor = self.update_temp(constructor, &mut stmts, node.expression());
                let args = self.erased_arguments(node)?;
                Ok(Some(sequence(
                    stmts,
                    library("dyn.constructSpread", vec![constructor, args, name]),
                )))
            }
            SyntaxKind::BinaryExpression => {
                let member = primitives::primitive_source(node.left());
                let Some((object, key)) = self.erased_reference(member)? else {
                    return Ok(None);
                };
                if let Some(operator) = updates::compound_operator(node.operator_token().kind()) {
                    let key = self.coerce(key, Type::Dyn, member)?;
                    return self
                        .dynamic_compound_update(node, operator, member, object, key)
                        .map(Some);
                }
                let mut stmts = Vec::new();
                let object = self.update_temp(object, &mut stmts, member.expression());
                let key = if matches!(key, Expr::StrLit { .. }) {
                    key
                } else {
                    self.update_temp(key, &mut stmts, member)
                };
                let value = self.expression(node.right())?;
                let value = self.update_temp(value, &mut stmts, node.right());
                self.materialize_erased_symbol_methods(&value.ty())?;
                let stored = self.coerce(value.clone(), Type::Dyn, node.right())?;
                stmts.push(self.checked_dynamic_property_set(node, object, key, stored)?);
                Ok(Some(sequence(stmts, value)))
            }
            SyntaxKind::PrefixUnaryExpression | SyntaxKind::PostfixUnaryExpression
                if matches!(
                    node.operator(),
                    SyntaxKind::PlusPlusToken | SyntaxKind::MinusMinusToken
                ) =>
            {
                let member = primitives::primitive_source(node.operand());
                let Some((object, key)) = self.erased_reference(member)? else {
                    return Ok(None);
                };
                let mut stmts = Vec::new();
                let object = self.update_temp(object, &mut stmts, member.expression());
                let key = self.coerce(key, Type::Dyn, member)?;
                let key = self.update_temp(key, &mut stmts, member);
                let value = self.dynamic_get(member, object.clone(), key.clone());
                self.finish_dynamic_update(node, stmts, object, key, value)
                    .map(Some)
            }
            SyntaxKind::DeleteExpression => self.erased_delete(node),
            _ => Ok(None),
        }
    }

    /// Reading this expression again has no effect of its own.
    fn repeatable(node: Node) -> bool {
        match node.kind() {
            SyntaxKind::Identifier | SyntaxKind::ThisKeyword => true,
            SyntaxKind::PropertyAccessExpression => Self::repeatable(node.expression()),
            _ => false,
        }
    }

    /// `delete object[key]`, and `delete object?.a[key]`, which deletes
    /// nothing when the chain stops early.
    fn erased_delete(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let member = receivers::reference_node(node.expression());
        if !matches!(
            member.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) || member.kind() == SyntaxKind::PropertyAccessExpression
            && member.name().kind() == SyntaxKind::PrivateIdentifier
        {
            return Ok(None);
        }
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        let mut conditions = Vec::new();
        // The links before the last one: each names an object that can be
        // missing. The value of the whole chain cannot tell a missing object
        // from a missing property, so these are tested on their own.
        let mut link = member.expression();
        while matches!(
            link.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) && link.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
        {
            if !link.question_dot_token().is_nil() {
                if !Self::repeatable(link.expression()) {
                    return Ok(None);
                }
                conditions.push(link.expression());
            }
            link = link.expression();
        }
        let missing = |lowerer: &mut Self, value: Expr, node: Node| Expr::DynTest {
            value: Box::new(value),
            test: "nullish".into(),
            negated: false,
            r#type: Type::Bool,
            loc: lowerer.loc(node),
        };
        let object = self.erased_operand(member.expression())?;
        let object = self.update_temp(object, &mut stmts, member.expression());
        let mut stopped = None;
        let mut tests = Vec::new();
        for condition in conditions.into_iter().rev() {
            let value = self.erased_operand(condition)?;
            tests.push(missing(self, value, condition));
        }
        if !member.question_dot_token().is_nil() {
            tests.push(missing(self, object.clone(), member));
        }
        for test in tests {
            stopped = Some(match stopped {
                None => test,
                Some(left) => Expr::Logical {
                    op: "||".into(),
                    left: Box::new(left),
                    right: Box::new(test),
                    r#type: Type::Bool,
                    loc: loc.clone(),
                },
            });
        }
        let key = self.erased_key(member)?;
        let key = self.coerce(key, Type::Dyn, member)?;
        self.ensure_exception_classes(node)?;
        let deleted = Expr::LibCall {
            r#fn: "dyn.keyDeleteComputed".into(),
            args: vec![
                object,
                key,
                Expr::BoolLit {
                    value: receivers::strict(node),
                    r#type: Type::Bool,
                    loc: loc.clone(),
                },
            ],
            r#type: Type::Bool,
            loc: loc.clone(),
        };
        let result = match stopped {
            None => deleted,
            Some(stopped) => Expr::Logical {
                op: "||".into(),
                left: Box::new(stopped),
                right: Box::new(deleted),
                r#type: Type::Bool,
                loc: loc.clone(),
            },
        };
        Ok(Some(Expr::Sequence {
            stmts,
            r#type: Type::Bool,
            result: Box::new(result),
            loc,
        }))
    }
}
