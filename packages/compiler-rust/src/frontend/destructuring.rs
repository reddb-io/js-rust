//! Destructuring patterns of any shape over live values.
//!
//! The specialized binding paths keep typed slots for the common flat
//! patterns. Everything else (nesting, defaults, rest elements, property and
//! element targets, in declarations, parameters, loops and assignments) reads
//! the source through the dynamic value it is, one element at a time and in
//! source order.
use super::*;

/// What the names of a pattern stand for.
#[derive(Clone, Copy)]
pub(super) enum Target {
    /// New `let` or `const` bindings, or parameters.
    Declare { mutable: bool, module: bool },
    /// Variables that exist already, hoisted `var` included.
    Assign,
}

enum Key {
    Index(usize),
    Name(String),
    Computed(Node),
}

struct Element {
    key: Key,
    target: Node,
    default: Option<Node>,
    rest: bool,
    site: Node,
}

/// Where an assignment pattern writes. A reference is evaluated before the
/// value it receives.
enum Place {
    Pattern(Node),
    Name(Node),
    Property(Box<(Expr, Expr)>),
}

pub(super) fn is_pattern(node: Node) -> bool {
    is_sequence(node)
        || matches!(
            node.kind(),
            SyntaxKind::ObjectBindingPattern | SyntaxKind::ObjectLiteralExpression
        )
}

fn is_sequence(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::ArrayBindingPattern | SyntaxKind::ArrayLiteralExpression
    )
}

/// Whether a binding pattern has a default anywhere, nested ones included.
pub(super) fn has_defaults(pattern: Node) -> bool {
    pattern.elements().into_iter().any(|element| {
        !bindings::omitted(element)
            && (!element.initializer().is_nil()
                || (is_pattern(element.name()) && has_defaults(element.name())))
    })
}

/// `target = default` inside an assignment pattern.
fn split_default(node: Node) -> (Node, Option<Node>) {
    if node.kind() == SyntaxKind::BinaryExpression
        && node.operator_token().kind() == SyntaxKind::EqualsToken
    {
        (
            primitives::primitive_source(node.left()),
            Some(node.right()),
        )
    } else {
        (primitives::primitive_source(node), None)
    }
}

/// `node` the way V8 names it in an error message.
pub(super) fn spelled(node: Node) -> String {
    let hidden = || "(intermediate value)".to_string();
    let node = primitives::primitive_source(node);
    match node.kind() {
        SyntaxKind::Identifier | SyntaxKind::NumericLiteral => node.text().to_string(),
        SyntaxKind::StringLiteral => format!("\"{}\"", node.text()),
        SyntaxKind::ThisKeyword => "this".into(),
        SyntaxKind::NullKeyword => "null".into(),
        SyntaxKind::TrueKeyword => "true".into(),
        SyntaxKind::FalseKeyword => "false".into(),
        SyntaxKind::VoidExpression => format!("(void {})", spelled(node.expression())),
        SyntaxKind::PropertyAccessExpression => {
            let dot = if node.question_dot_token().is_nil() {
                "."
            } else {
                "?."
            };
            format!("{}{dot}{}", spelled(node.expression()), node.name().text())
        }
        SyntaxKind::ElementAccessExpression => {
            let argument = primitives::primitive_source(node.argument_expression());
            let receiver = spelled(node.expression());
            if argument.kind() == SyntaxKind::StringLiteral {
                format!("{receiver}.{}", argument.text())
            } else {
                format!("{receiver}[{}]", spelled(argument))
            }
        }
        SyntaxKind::CallExpression => format!("{}(...)", spelled(node.expression())),
        SyntaxKind::BinaryExpression
            if matches!(
                node.operator_token().kind(),
                SyntaxKind::BarBarToken
                    | SyntaxKind::AmpersandAmpersandToken
                    | SyntaxKind::QuestionQuestionToken
            ) =>
        {
            let operator = match node.operator_token().kind() {
                SyntaxKind::BarBarToken => "||",
                SyntaxKind::AmpersandAmpersandToken => "&&",
                _ => "??",
            };
            format!(
                "({} {operator} {})",
                spelled(node.left()),
                spelled(node.right())
            )
        }
        SyntaxKind::ConditionalExpression => hidden().repeat(3),
        SyntaxKind::ObjectLiteralExpression if node.properties().is_empty() => "{}".into(),
        SyntaxKind::ObjectLiteralExpression => format!("{{{}}}", hidden()),
        _ => hidden(),
    }
}

/// What destructuring undefined and null through `pattern` reports.
fn nullish_messages(pattern: Node) -> [String; 2] {
    // The property the pattern reads first, unless a default follows it.
    let mut first = None;
    let mut defaulted = false;
    if pattern.kind() == SyntaxKind::ObjectBindingPattern {
        if let Some(element) = pattern.elements().into_iter().next()
            && element.dot_dot_dot_token().is_nil()
        {
            first = Some(if element.property_name().is_nil() {
                element.name()
            } else {
                element.property_name()
            });
            defaulted = !element.initializer().is_nil();
        }
    } else if let Some(property) = pattern.properties().into_iter().next() {
        match property.kind() {
            SyntaxKind::ShorthandPropertyAssignment => {
                first = Some(property.name());
                defaulted = !property.object_assignment_initializer().is_nil();
            }
            SyntaxKind::PropertyAssignment => {
                first = Some(property.name());
                defaulted = split_default(property.initializer()).1.is_some();
            }
            _ => {}
        }
    }
    let first = first
        .filter(|name| name.kind() != SyntaxKind::ComputedPropertyName)
        .map(|name| name.text().to_string());
    let owner = pattern.parent();
    let source = match owner.kind() {
        SyntaxKind::VariableDeclaration if !owner.initializer().is_nil() => {
            Some(spelled(owner.initializer()))
        }
        SyntaxKind::VariableDeclaration if owner.parent().kind() == SyntaxKind::CatchClause => {
            Some(".catch".into())
        }
        SyntaxKind::VariableDeclaration => Some(".for".into()),
        SyntaxKind::Parameter if owner.initializer().is_nil() => None,
        SyntaxKind::Parameter => Some("(intermediate value)".repeat(3)),
        SyntaxKind::BinaryExpression => Some(spelled(owner.right())),
        SyntaxKind::ParenthesizedExpression => None,
        _ => {
            // A nested pattern reads its property like any other expression.
            return ["undefined", "null"].map(|value| match &first {
                Some(name) => format!("Cannot read properties of {value} (reading '{name}')"),
                None => format!("Cannot read properties of {value}"),
            });
        }
    };
    [("undefined", "undefined"), ("null", "object null")].map(|(value, argument)| {
        let source = source.as_deref().unwrap_or(argument);
        match &first {
            Some(name) if defaulted => {
                format!("Cannot read properties of {value} (reading '{name}')")
            }
            Some(name) => {
                format!("Cannot destructure property '{name}' of '{source}' as it is {value}.")
            }
            None => format!("Cannot destructure '{source}' as it is {value}."),
        }
    })
}

/// What destructuring a value that is not iterable through the array
/// `pattern` reports. V8 names the source of a declaration, and describes the
/// value itself everywhere else.
pub(super) fn iteration_message(pattern: Node) -> Option<String> {
    let owner = pattern.parent();
    if owner.kind() != SyntaxKind::VariableDeclaration
        || owner.parent().kind() == SyntaxKind::CatchClause
    {
        return None;
    }
    if owner.initializer().is_nil() {
        return Some(".for is not iterable".into());
    }
    let source = primitives::primitive_source(owner.initializer());
    match source.kind() {
        SyntaxKind::Identifier
        | SyntaxKind::NullKeyword
        | SyntaxKind::TrueKeyword
        | SyntaxKind::FalseKeyword
        | SyntaxKind::BigIntLiteral
        | SyntaxKind::ConditionalExpression => Some(format!("{} is not iterable", spelled(source))),
        SyntaxKind::CallExpression => Some(format!(
            "{} is not a function or its return value is not iterable",
            spelled(source.expression())
        )),
        _ => None,
    }
}

/// What spreading `source` into an array reports when it is not iterable.
pub(super) fn spread_message(source: Node) -> Option<String> {
    match source.kind() {
        SyntaxKind::Identifier
        | SyntaxKind::PropertyAccessExpression
        | SyntaxKind::ElementAccessExpression => {
            Some(format!("{} is not iterable", spelled(source)))
        }
        SyntaxKind::CallExpression => Some(format!(
            "{} is not a function or its return value is not iterable",
            spelled(source.expression())
        )),
        _ => None,
    }
}

fn present(node: Node) -> Option<Node> {
    (!node.is_nil()).then_some(node)
}

impl Lowerer<'_> {
    fn pattern_property(&self, name: Node) -> Result<Key, String> {
        if name.kind() == SyntaxKind::ComputedPropertyName {
            return Ok(Key::Computed(name.expression()));
        }
        self.data_property_name(name)
            .map(Key::Name)
            .ok_or_else(|| self.refuse(name, "destructured property name is not ported"))
    }

    fn pattern_elements(&self, pattern: Node) -> Result<Vec<Element>, String> {
        let mut elements = Vec::new();
        match pattern.kind() {
            SyntaxKind::ArrayBindingPattern => {
                for (index, element) in pattern.elements().iter().enumerate() {
                    if bindings::omitted(element) {
                        continue;
                    }
                    elements.push(Element {
                        key: Key::Index(index),
                        target: element.name(),
                        default: present(element.initializer()),
                        rest: !element.dot_dot_dot_token().is_nil(),
                        site: element,
                    });
                }
            }
            SyntaxKind::ArrayLiteralExpression => {
                for (index, element) in pattern.elements().iter().enumerate() {
                    if element.kind() == SyntaxKind::OmittedExpression {
                        continue;
                    }
                    let rest = element.kind() == SyntaxKind::SpreadElement;
                    let (target, default) = if rest {
                        (primitives::primitive_source(element.expression()), None)
                    } else {
                        split_default(element)
                    };
                    elements.push(Element {
                        key: Key::Index(index),
                        target,
                        default,
                        rest,
                        site: element,
                    });
                }
            }
            SyntaxKind::ObjectBindingPattern => {
                for element in pattern.elements() {
                    let rest = !element.dot_dot_dot_token().is_nil();
                    elements.push(Element {
                        key: if rest || element.property_name().is_nil() {
                            Key::Name(element.name().text().to_string())
                        } else {
                            self.pattern_property(element.property_name())?
                        },
                        target: element.name(),
                        default: present(element.initializer()),
                        rest,
                        site: element,
                    });
                }
            }
            _ => {
                for property in pattern.properties() {
                    let (key, target, default, rest) = match property.kind() {
                        SyntaxKind::ShorthandPropertyAssignment => (
                            Key::Name(property.name().text().to_string()),
                            property.name(),
                            present(property.object_assignment_initializer()),
                            false,
                        ),
                        SyntaxKind::PropertyAssignment => {
                            let (target, default) = split_default(property.initializer());
                            (
                                self.pattern_property(property.name())?,
                                target,
                                default,
                                false,
                            )
                        }
                        SyntaxKind::SpreadAssignment => (
                            Key::Name(String::new()),
                            primitives::primitive_source(property.expression()),
                            None,
                            true,
                        ),
                        _ => return Err(self.refuse(property, "invalid destructuring target")),
                    };
                    elements.push(Element {
                        key,
                        target,
                        default,
                        rest,
                        site: property,
                    });
                }
            }
        }
        Ok(elements)
    }

    /// Bind or assign every name of `pattern` from `source`.
    pub(super) fn destructure(
        &mut self,
        pattern: Node,
        source: Expr,
        target: Target,
    ) -> Result<Vec<Stmt>, String> {
        self.ensure_exception_classes(pattern)?;
        let elements = self.pattern_elements(pattern)?;
        let mut body = Vec::new();
        let source = self.coerce(source, Type::Dyn, pattern)?;
        let mut source = self.update_temp(source, &mut body, pattern);
        let rest = elements.last().is_some_and(|element| element.rest);
        if is_sequence(pattern) {
            let items = Expr::DynIterN {
                value: Box::new(source),
                // The rest element drains the iterator, so read it once.
                count: if rest {
                    usize::MAX
                } else {
                    pattern.elements().len()
                },
                message: iteration_message(pattern),
                r#type: Type::Dyn,
                loc: self.loc(pattern),
            };
            source = self.update_temp(items, &mut body, pattern);
        } else {
            self.require_destructurable(source.clone(), rest, pattern, &mut body);
        }
        let mut names = Vec::new();
        let mut computed = Vec::new();
        for element in elements {
            let site = element.site;
            // A computed key runs before the target it feeds.
            let key = match element.key {
                Key::Index(index) => self.pattern_key(index.to_string(), site),
                Key::Name(name) => {
                    if !element.rest {
                        names.push(name.clone());
                    }
                    self.pattern_key(name, site)
                }
                Key::Computed(node) => {
                    let key = self.dynamic_read_key_expression(node)?;
                    let key = self.coerce(key, Type::Dyn, node)?;
                    let key = self.update_temp(key, &mut body, node);
                    computed.push(key.clone());
                    key
                }
            };
            let place = self.pattern_place(element.target, target, &mut body)?;
            let value = if !element.rest {
                self.dynamic_get(site, source.clone(), key)
            } else if is_sequence(pattern) {
                let start = Expr::NumLit {
                    value: (pattern.elements().len() - 1) as f64,
                    spelling: None,
                    r#type: Type::F64,
                    loc: self.loc(site),
                };
                Expr::DynInvoke {
                    recv: Box::new(source.clone()),
                    method: "slice".into(),
                    callee_name: "Array.prototype.slice".into(),
                    optional: false,
                    args: vec![self.coerce(start, Type::Dyn, site)?],
                    r#type: Type::Dyn,
                    loc: self.loc(site),
                }
            } else {
                self.pattern_object_rest(site, source.clone(), &names, &computed, &mut body)?
            };
            let value = if let Some(default) = element.default {
                // Only undefined takes the default, which runs lazily.
                let read = self.update_temp(value, &mut body, site);
                self.default_value(read, default, site)?
            } else {
                value
            };
            match place {
                Place::Pattern(nested) => body.extend(self.destructure(nested, value, target)?),
                Place::Name(name) => body.push(match target {
                    Target::Declare { mutable, module } => {
                        self.publish_binding(name, value, mutable, module, site)?
                    }
                    Target::Assign => self.assign_name(name, value, site)?,
                }),
                Place::Property(property) => {
                    let (receiver, key) = *property;
                    body.push(self.checked_dynamic_property_set(site, receiver, key, value)?);
                }
            }
        }
        Ok(body)
    }

    fn pattern_key(&self, name: String, node: Node) -> Expr {
        Expr::StrLit {
            value: name,
            r#type: Type::String,
            loc: self.loc(node),
        }
    }

    fn pattern_test(&self, value: Expr, test: &str, node: Node) -> Expr {
        Expr::DynTest {
            value: Box::new(value),
            test: test.into(),
            negated: false,
            r#type: Type::Bool,
            loc: self.loc(node),
        }
    }

    fn default_value(&mut self, read: Expr, default: Node, node: Node) -> Result<Expr, String> {
        Ok(Expr::Ternary {
            cond: Box::new(self.pattern_test(read.clone(), "undefined", node)),
            then: Box::new(self.expected_expression(default, Type::Dyn)?),
            else_: Box::new(read),
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    /// The own properties of `source` that no earlier element read.
    fn pattern_object_rest(
        &mut self,
        site: Node,
        source: Expr,
        names: &[String],
        computed: &[Expr],
        body: &mut Vec<Stmt>,
    ) -> Result<Expr, String> {
        let rest = self.object_parameter_rest(site, source, names, Type::Dyn)?;
        let rest = self.update_temp(rest, body, site);
        for key in computed {
            body.push(Stmt::Expression {
                expr: Expr::LibCall {
                    r#fn: "dyn.keyDeleteComputed".into(),
                    args: vec![
                        rest.clone(),
                        key.clone(),
                        Expr::BoolLit {
                            value: true,
                            r#type: Type::Bool,
                            loc: self.loc(site),
                        },
                    ],
                    r#type: Type::Bool,
                    loc: self.loc(site),
                },
                loc: self.loc(site),
            });
        }
        Ok(rest)
    }

    /// Destructuring null or undefined throws even for `{}`.
    fn require_destructurable(
        &mut self,
        source: Expr,
        rest: bool,
        pattern: Node,
        body: &mut Vec<Stmt>,
    ) {
        body.push(self.destructurable(source.clone(), pattern));
        if rest {
            let loc = self.loc(pattern);
            body.push(Stmt::Expression {
                expr: Expr::LibCall {
                    r#fn: "dyn.objectRestCheck".into(),
                    args: vec![source],
                    r#type: Type::Void,
                    loc: loc.clone(),
                },
                loc,
            });
        }
    }

    /// Throw Node's TypeError when `source`, which `pattern` is about to read,
    /// is null or undefined.
    pub(super) fn destructurable(&self, source: Expr, pattern: Node) -> Stmt {
        let loc = self.loc(pattern);
        let [undefined, null] = nullish_messages(pattern);
        Stmt::Expression {
            expr: Expr::LibCall {
                r#fn: "dyn.destructurable".into(),
                args: vec![
                    source,
                    self.pattern_key(undefined, pattern),
                    self.pattern_key(null, pattern),
                ],
                r#type: Type::Void,
                loc: loc.clone(),
            },
            loc,
        }
    }

    fn pattern_place(
        &mut self,
        node: Node,
        target: Target,
        body: &mut Vec<Stmt>,
    ) -> Result<Place, String> {
        if is_pattern(node) {
            return Ok(Place::Pattern(node));
        }
        if node.kind() == SyntaxKind::Identifier {
            return Ok(Place::Name(node));
        }
        if matches!(target, Target::Assign)
            && matches!(
                node.kind(),
                SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
            )
            && !node.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
            && node.expression().kind() != SyntaxKind::SuperKeyword
        {
            let receiver = self.expression(node.expression())?;
            let receiver = self.coerce(receiver, Type::Dyn, node.expression())?;
            let receiver = self.update_temp(receiver, body, node.expression());
            let key = if node.kind() == SyntaxKind::ElementAccessExpression {
                let argument = node.argument_expression();
                let key = self.expression(argument)?;
                let key = self.coerce(key, Type::Dyn, argument)?;
                self.update_temp(key, body, argument)
            } else if node.name().kind() == SyntaxKind::Identifier {
                self.pattern_key(node.name().text().to_string(), node.name())
            } else {
                return Err(self.refuse(node, "destructured private fields are not ported"));
            };
            return Ok(Place::Property(Box::new((receiver, key))));
        }
        Err(self.refuse(node, "destructuring target is not ported"))
    }

    /// Store what a loop head or pattern element received.
    pub(super) fn write_target(&mut self, node: Node, value: Expr) -> Result<Vec<Stmt>, String> {
        let node = primitives::primitive_source(node);
        let mut body = Vec::new();
        match self.pattern_place(node, Target::Assign, &mut body)? {
            Place::Pattern(pattern) => {
                body.extend(self.destructure(pattern, value, Target::Assign)?);
            }
            Place::Name(name) => body.push(self.assign_name(name, value, node)?),
            Place::Property(property) => {
                let (receiver, key) = *property;
                let value = self.coerce(value, Type::Dyn, node)?;
                body.push(self.checked_dynamic_property_set(node, receiver, key, value)?);
            }
        }
        Ok(body)
    }

    /// Store a live value in a variable that exists already.
    pub(super) fn assign_name(
        &mut self,
        name: Node,
        value: Expr,
        site: Node,
    ) -> Result<Stmt, String> {
        let symbol = self.symbol(name);
        let local = self.binding(name)?;
        if !local.mutable
            || local.r#type == Type::Caught
            || self.caught_aliases.contains_key(&symbol)
        {
            return Err(self.refuse(name, "destructuring requires mutable native bindings"));
        }
        let view = self
            .var_types
            .get(&symbol)
            .cloned()
            .unwrap_or_else(|| local.r#type.clone());
        let value = self.coerce(value, view, site)?;
        let value = self.coerce(value, local.r#type, site)?;
        if self.var_types.contains_key(&symbol) {
            self.var_assignment_fact(symbol, &value);
        }
        Ok(Stmt::Assign {
            local_id: local.id,
            value,
            initializes_global: false,
            loc: self.loc(site),
        })
    }

    /// A declaration whose pattern or annotation the typed paths leave out.
    pub(super) fn destructuring_declaration(
        &mut self,
        declaration: Node,
        target: Target,
    ) -> Result<Vec<Stmt>, String> {
        let initializer = declaration.initializer();
        if initializer.is_nil() {
            return Err(self.refuse(declaration, "a destructuring declaration needs a value"));
        }
        let source = if declaration.type_().is_nil() {
            self.expression(initializer)?
        } else {
            // An annotation without a native layout still types the names.
            let annotated = self.ty(declaration.type_()).unwrap_or(Type::Dyn);
            self.expected_expression(initializer, annotated)?
        };
        self.destructure(declaration.name(), source, target)
    }

    /// A parameter whose pattern the typed paths leave out.
    pub(super) fn destructuring_parameter(
        &mut self,
        node: Node,
        param: &Param,
    ) -> Result<Vec<Stmt>, String> {
        let mut body = self.bind_parameter(None, param)?;
        let incoming = self.locals.last().expect("the incoming parameter").clone();
        let incoming = self.construction_read(&incoming, node);
        let value = if node.initializer().is_nil() {
            incoming
        } else {
            let incoming = self.coerce(incoming, Type::Dyn, node)?;
            self.default_value(incoming, node.initializer(), node)?
        };
        body.extend(self.destructure(
            node.name(),
            value,
            Target::Declare {
                mutable: true,
                module: false,
            },
        )?);
        Ok(body)
    }

    /// `[a, this.b = 1] = value` and `({ a: [b], ...c } = value)` evaluate to
    /// the value they read.
    pub(super) fn destructuring_assignment(&mut self, node: Node) -> Result<Expr, String> {
        let right = self.expression(node.right())?;
        let mut stmts = Vec::new();
        let result = self.update_temp(right, &mut stmts, node.right());
        stmts.extend(self.destructure(
            primitives::primitive_source(node.left()),
            result.clone(),
            Target::Assign,
        )?);
        Ok(Expr::Sequence {
            stmts,
            r#type: result.ty(),
            result: Box::new(result),
            loc: self.loc(node),
        })
    }
}
