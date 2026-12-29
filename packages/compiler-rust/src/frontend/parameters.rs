//! Fixed native call slots; omission is an undefined tag, defaults run in the callee.
use super::*;

pub(super) fn erased_rest(ty: &Type) -> bool {
    matches!(ty, Type::Func { rest: true, params, .. }
        if matches!(params.as_slice(), [Type::Array { elem }] if **elem == Type::Dyn))
}

impl Lowerer<'_> {
    /// A single generic rest slot whose elements and result are both
    /// T | undefined can share the existing dynamic array/call contract.
    /// Plain T[], constrained generics and tuple spreads have other ABIs.
    pub(super) fn optional_generic_rest(&mut self, node: Node, params: &[Node]) -> bool {
        let [param] = params else {
            return false;
        };
        if node.kind() != SyntaxKind::FunctionDeclaration
            || node.type_parameters().len() != 1
            || !node.asterisk_token().is_nil()
            || node.modifier_flags().intersects(ModifierFlags::ASYNC)
            || param.name().kind() != SyntaxKind::Identifier
            || param.type_().is_nil()
            || node.type_().is_nil()
        {
            return false;
        }
        let parameter = node.type_parameters().into_iter().next().unwrap();
        if !parameter.constraint().is_nil() {
            return false;
        }
        let parameter_type = self.checker.get_type_at_location(parameter.name());
        let array = self.checker.get_type_from_type_node_exported(param.type_());
        if !self.checker.is_array_type(array) {
            return false;
        }
        let element = self.checker.get_element_type_of_array_type(array);
        let result = self.checker.get_type_from_type_node_exported(node.type_());
        if element != result || !self.checker.ty(element).flags.intersects(TypeFlags::UNION) {
            return false;
        }
        let arms = self.checker.ty(element).types();
        arms.len() == 2
            && arms.contains(&parameter_type)
            && arms
                .iter()
                .any(|id| self.checker.ty(*id).flags.intersects(TypeFlags::UNDEFINED))
    }
}

/// Whether an identifier spells a property (`call.arguments`,
/// `{ arguments: value }`, member and binding property names) instead of
/// reading a binding. Shorthand `{ arguments }` reads the binding.
pub(super) fn is_property_name(node: Node) -> bool {
    let parent = node.parent();
    node.kind() == SyntaxKind::Identifier
        && !parent.is_nil()
        && match parent.kind() {
            SyntaxKind::PropertyAccessExpression
            | SyntaxKind::PropertyAssignment
            | SyntaxKind::PropertyDeclaration
            | SyntaxKind::PropertySignature
            | SyntaxKind::MethodDeclaration
            | SyntaxKind::MethodSignature
            | SyntaxKind::GetAccessor
            | SyntaxKind::SetAccessor
            | SyntaxKind::EnumMember => parent.name() == node,
            SyntaxKind::BindingElement => parent.property_name() == node,
            SyntaxKind::QualifiedName => parent.right() == node,
            _ => false,
        }
}

pub(super) fn arguments_reference(function: Node) -> Option<Node> {
    arguments_reference_except(function, Node::NIL)
}

/// The first `arguments` reference in `function` other than `skip`.
pub(super) fn arguments_reference_except(function: Node, skip: Node) -> Option<Node> {
    fn visit(node: Node, skip: Node, found: &mut Option<Node>) {
        if found.is_some() {
            return;
        }
        node.for_each_child(&mut |child: Node| {
            if child.kind() == SyntaxKind::Identifier
                && child.text() == "arguments"
                && !is_property_name(child)
                && child != skip
            {
                *found = Some(child);
                return true;
            }
            // Arrow functions inherit the surrounding arguments object;
            // ordinary nested functions and classes own a different one.
            if !matches!(
                child.kind(),
                SyntaxKind::FunctionDeclaration
                    | SyntaxKind::FunctionExpression
                    | SyntaxKind::MethodDeclaration
                    | SyntaxKind::Constructor
                    | SyntaxKind::GetAccessor
                    | SyntaxKind::SetAccessor
                    | SyntaxKind::ClassDeclaration
                    | SyntaxKind::ClassExpression
            ) {
                visit(child, skip, found);
            }
            found.is_some()
        });
    }
    let mut found = None;
    if !function.body().is_nil() {
        visit(function.body(), skip, &mut found);
    }
    found
}

impl Lowerer<'_> {
    pub(super) fn parameter_symbol(&mut self, node: Node) -> u32 {
        if node.is_nil() || node.name().is_nil() {
            return 0;
        }
        let parent = node.parent();
        if !parent.is_nil()
            && parent.kind() == SyntaxKind::Constructor
            && classes::parameter_property(node)
        {
            // The declaration-name symbol denotes the instance property; bare
            // references in defaults and the constructor body denote a local.
            self.checker
                .get_symbols_of_parameter_property_declaration(node, node.name().text())
                .0
                .0
        } else {
            self.symbol(node.name())
        }
    }

    /// Unpack a public rest contract without changing callable identity or
    /// exposing its transport vector as a source parameter. Typed rest
    /// elements are boxed for ordinary JavaScript formals; an omitted formal
    /// remains the JavaScript `undefined` value rather than inventing a native
    /// scalar default.
    pub(super) fn bind_erased_rest_formals(
        &mut self,
        nodes: &[Node],
        incoming: &Param,
    ) -> Result<Vec<Stmt>, String> {
        let mut body = Vec::new();
        for (index, node) in nodes.iter().copied().enumerate() {
            let loc = self.loc(node);
            let read = || Expr::VarRef {
                local_id: incoming.local_id.clone(),
                r#type: incoming.r#type.clone(),
                loc: loc.clone(),
            };
            let offset = || Expr::NumLit {
                value: index as f64,
                spelling: None,
                r#type: Type::F64,
                loc: loc.clone(),
            };
            if !node.dot_dot_dot_token().is_nil() {
                let ty = incoming.r#type.clone();
                let formal = Param {
                    local_id: format!("v{}", self.locals.len()),
                    name: node.name().text().into(),
                    r#type: ty.clone(),
                };
                body.push(Stmt::VarDecl {
                    local_id: formal.local_id.clone(),
                    init: Expr::ArrayIntrinsic {
                        method: "slice".into(),
                        receiver: Box::new(read()),
                        args: vec![offset()],
                        r#type: ty,
                        loc: loc.clone(),
                    },
                    loc,
                });
                body.extend(self.bind_parameter(Some(node), &formal)?);
                continue;
            }
            let Type::Array { elem } = &incoming.r#type else {
                unreachable!("validated rest transport")
            };
            let present = Expr::ArrayGet {
                arr: Box::new(read()),
                index: Box::new(offset()),
                r#type: (**elem).clone(),
                loc: loc.clone(),
            };
            let present = if **elem == Type::Dyn {
                present
            } else {
                self.coerce(present, Type::Dyn, node)?
            };
            let value = Expr::Ternary {
                cond: Box::new(Expr::Bin {
                    op: "<".into(),
                    left: Box::new(offset()),
                    right: Box::new(Expr::ArrayIntrinsic {
                        method: "length".into(),
                        receiver: Box::new(read()),
                        args: vec![],
                        r#type: Type::F64,
                        loc: loc.clone(),
                    }),
                    r#type: Type::Bool,
                    loc: loc.clone(),
                }),
                then: Box::new(present),
                else_: Box::new(self.coerce(
                    Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: loc.clone(),
                    },
                    Type::Dyn,
                    node,
                )?),
                r#type: Type::Dyn,
                loc: loc.clone(),
            };
            let formal = Param {
                local_id: format!("v{}", self.locals.len()),
                name: node.name().text().into(),
                r#type: Type::Dyn,
            };
            // Incoming values must exist before the default reads the slot.
            body.push(Stmt::VarDecl {
                local_id: formal.local_id.clone(),
                init: value,
                loc,
            });
            body.extend(self.bind_parameter(Some(node), &formal)?);
            // JS annotations do not prove that an omitted public argument is
            // present. Keep its live value for tests, defaults and captures.
            if node.name().kind() == SyntaxKind::Identifier {
                let symbol = self.symbol(node.name());
                self.var_types.insert(symbol, Type::Dyn);
                self.var_defined.remove(&symbol);
            }
        }
        Ok(body)
    }

    pub(super) fn javascript_flag_parameter(&self, node: Node, ty: &Type) -> bool {
        // JavaScript callers can interchange optional numeric masks and
        // boolean flags regardless of a JSDoc annotation. Keep the original
        // value for equality, typeof and forwarding to other functions.
        parameter_abi::is_javascript(node)
            && node.initializer().is_nil()
            && node.dot_dot_dot_token().is_nil()
            && ((*ty == Type::Bool && !node.type_().is_nil())
                || matches!(*ty, Type::Union { union_id } if self.unions[union_id].arms.len() == 2
                    && self.unions[union_id].arms.iter().any(|arm| matches!(arm, Type::Bool | Type::F64))
                    && self.unions[union_id].arms.contains(&Type::Undefined)))
    }

    pub(super) fn parameter_type(&mut self, node: Node, ty: Type) -> Result<Type, String> {
        let symbol = self.parameter_symbol(node);
        if self.reassigned.opened.contains(&node) || self.reassigned.cleared.contains_key(&node) {
            return Ok(Type::Dyn);
        }
        if self.javascript_flag_parameter(node, &ty) {
            self.flag_parameters.insert(symbol);
            return Ok(Type::Dyn);
        }
        // A JS callback that destructures an object or enumerates its own
        // keys can receive a class instance. Projecting it to a record at
        // entry loses prototype getters and can reject the instance outright.
        if matches!(ty, Type::Record { .. })
            && parameter_abi::is_javascript(node)
            && node.initializer().is_nil()
            && (node.name().kind() == SyntaxKind::ObjectBindingPattern
                || (symbol != 0 && self.enumerates_argument(node.parent().body(), symbol)))
        {
            return Ok(Type::Dyn);
        }
        // `function f([a, b])` takes any iterable: the pattern only suggests
        // an array type. A callback keeps the element type its caller has.
        if parameter_abi::is_javascript(node)
            && node.type_().is_nil()
            && node.dot_dot_dot_token().is_nil()
            && node.name().kind() == SyntaxKind::ArrayBindingPattern
            && (matches!(&ty, Type::Array { elem } if **elem == Type::Dyn)
                || matches!(ty, Type::Generator { .. })
                || !matches!(
                    node.parent().kind(),
                    SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
                ))
        {
            return Ok(Type::Dyn);
        }
        // `{ replacer = null } = {}` declares no null-only field: like a null
        // parameter default, it accepts whatever the caller passes.
        if parameter_abi::is_javascript(node)
            && node.name().kind() == SyntaxKind::ObjectBindingPattern
            && node.name().elements().into_iter().any(|element| {
                !element.initializer().is_nil()
                    && element.initializer().kind() == SyntaxKind::NullKeyword
            })
        {
            return Ok(Type::Dyn);
        }
        // A JS call through an erased function can supply only the required
        // arguments. A later scalar flag may explicitly compare against
        // false, which is observably different from an omitted argument.
        if matches!(ty, Type::Bool | Type::F64 | Type::String)
            && parameter_abi::is_javascript(node)
            && node.initializer().is_nil()
            && node.dot_dot_dot_token().is_nil()
            && receivers::parameters(node.parent())
                .into_iter()
                .take_while(|earlier| *earlier != node)
                .any(|earlier| !earlier.initializer().is_nil())
        {
            return Ok(Type::Dyn);
        }
        if self.data_bindings.contains(&symbol) {
            return Ok(Type::Dyn);
        }
        // JSDoc can describe a string where the implementation calls RegExp
        // methods. Keep the live argument in both the signature and its
        // callable view so method dispatch observes the actual object.
        if ty == Type::String
            && parameter_abi::is_javascript(node)
            && node.name().kind() == SyntaxKind::Identifier
            && symbol != 0
            && ((node.type_().is_nil()
                && self.parameter_calls_regex_method(node.parent().body(), symbol))
                || self.parameter_needs_js_coercion(node.parent().body(), symbol)
                || self.parameter_forwarded_to_predicate(node.parent().body(), symbol))
        {
            return Ok(Type::Dyn);
        }
        // An unchecked public JS callback can receive null or undefined
        // through an erased member call even when JSDoc only lists a record.
        // A leading presence check must run before any record projection.
        if matches!(ty, Type::Record { .. } | Type::String | Type::Array { .. })
            && symbol != 0
            && parameter_abi::is_javascript(node)
            && node.initializer().is_nil()
            && node.name().kind() == SyntaxKind::Identifier
            && (self.has_record_presence_guard(node, symbol)
                || (matches!(ty, Type::Array { .. }) && self.guards_array_argument(node, symbol)))
        {
            return Ok(Type::Dyn);
        }
        if parameter_abi::is_javascript(node)
            && !node.initializer().is_nil()
            && node.initializer().kind() == SyntaxKind::NullKeyword
            && matches!(ty, Type::Null | Type::Undefined)
        {
            // In checked JavaScript a null default does not declare a
            // null-only public ABI. It is the conventional sentinel for an
            // otherwise unannotated value (for example an optional event
            // name), so retain the owning dynamic argument contract.
            return Ok(Type::Dyn);
        }
        if parameter_abi::is_javascript(node) && self.parameter_typeof_other(node, symbol, &ty) {
            // `(dest = process.stdout.fd) => { if (typeof dest === 'object')`
            // (pino.destination) and zod's `cleanParams(params)` testing
            // `typeof params === "function"`: inference (a default, or the
            // observed call sites) only suggests a JavaScript type; a typeof
            // test for a tag it cannot produce shows the slot takes others.
            return Ok(Type::Dyn);
        }
        // `callback = null` in the body (undici's connector releases its
        // callback before invoking it): the JavaScript slot also holds null.
        let assigned_null = parameter_abi::is_javascript(node)
            && !matches!(ty, Type::Dyn | Type::Null)
            && self.parameter_assigned_null(node, symbol);
        if assigned_null
            && node.question_token().is_nil()
            && node.initializer().is_nil()
            && !self.js_absence_parameters.contains(&symbol)
        {
            let mut arms = match ty {
                Type::Union { union_id } => self.unions[union_id].arms.clone(),
                _ => vec![ty],
            };
            if !arms.contains(&Type::Null) {
                arms.push(Type::Null);
            }
            return self.intern_union(arms).ok_or_else(|| {
                self.refuse(
                    node,
                    "null-assigned parameter has no native union representation",
                )
            });
        }
        if node.question_token().is_nil()
            && node.initializer().is_nil()
            && !self.js_absence_parameters.contains(&symbol)
        {
            return Ok(ty);
        }
        let mut arms = match ty {
            Type::Union { union_id } => self.unions[union_id].arms.clone(),
            _ => vec![ty],
        };
        if (self.js_null_parameters.contains(&symbol) || assigned_null)
            && !arms.contains(&Type::Null)
        {
            arms.push(Type::Null);
        }
        arms.push(Type::Undefined);
        self.intern_union(arms).ok_or_else(|| {
            self.refuse(
                node,
                "optional parameter has no native union representation",
            )
        })
    }

    pub(super) fn parameter_calls_regex_method(&mut self, node: Node, symbol: u32) -> bool {
        if node.is_nil() {
            return false;
        }
        if node.kind() == SyntaxKind::CallExpression
            && node.expression().kind() == SyntaxKind::PropertyAccessExpression
            && matches!(node.expression().name().text(), "exec" | "test")
        {
            let recv = receivers::reference_node(node.expression().expression());
            if recv.kind() == SyntaxKind::Identifier && self.symbol(recv) == symbol {
                return true;
            }
        }
        let mut found = false;
        node.for_each_child(&mut |child| {
            found = self.parameter_calls_regex_method(child, symbol);
            found
        });
        found
    }

    fn enumerates_argument(&mut self, node: Node, symbol: u32) -> bool {
        if node.is_nil() {
            return false;
        }
        if node.kind() == SyntaxKind::CallExpression
            && node.expression().kind() == SyntaxKind::PropertyAccessExpression
            && matches!(
                node.expression().name().text(),
                "keys" | "entries" | "values"
            )
            && let Some(arg) = node.arguments().into_iter().next()
            && arg.kind() == SyntaxKind::Identifier
            && self.symbol(arg) == symbol
            && self.standard_object(node.expression().expression())
        {
            return true;
        }
        let mut found = false;
        node.for_each_child(&mut |child| {
            found = self.enumerates_argument(child, symbol);
            found
        });
        found
    }

    // JavaScript type guards often forward the original value to several
    // predicates. Checking a JSDoc string on entry would reject inputs
    // before the predicates could classify them.
    fn parameter_forwarded_to_predicate(&mut self, body: Node, symbol: u32) -> bool {
        fn forwarded(lowerer: &mut Lowerer<'_>, expr: Node, symbol: u32) -> bool {
            if expr.is_nil() {
                return false;
            }
            let expr = receivers::reference_node(expr);
            match expr.kind() {
                SyntaxKind::BinaryExpression
                    if matches!(
                        expr.operator_token().kind(),
                        SyntaxKind::AmpersandAmpersandToken | SyntaxKind::BarBarToken
                    ) =>
                {
                    forwarded(lowerer, expr.left(), symbol)
                        || forwarded(lowerer, expr.right(), symbol)
                }
                SyntaxKind::CallExpression => expr.arguments().into_iter().any(|arg| {
                    arg.kind() == SyntaxKind::Identifier && lowerer.symbol(arg) == symbol
                }),
                _ => false,
            }
        }
        if body.is_nil() || body.kind() != SyntaxKind::Block {
            return false;
        }
        body.statements().into_iter().any(|stmt| {
            stmt.kind() == SyntaxKind::ReturnStatement
                && !stmt.expression().is_nil()
                && stmt.expression().kind() == SyntaxKind::BinaryExpression
                && forwarded(self, stmt.expression(), symbol)
        })
    }

    // A JSDoc string can arrive as a boolean or another primitive in JS.
    // Preserve it until the operator applies ToBoolean or the URI builtin
    // applies ToString. Entry checks would reject it before coercion.
    pub(super) fn parameter_needs_js_coercion(&mut self, node: Node, symbol: u32) -> bool {
        if node.is_nil() {
            return false;
        }
        if node.kind() == SyntaxKind::CallExpression
            && node.expression().kind() == SyntaxKind::Identifier
            && matches!(
                node.expression().text(),
                "encodeURI" | "encodeURIComponent" | "decodeURI" | "decodeURIComponent"
            )
            && let Some(arg) = node.arguments().into_iter().next()
            && arg.kind() == SyntaxKind::Identifier
            && self.symbol(arg) == symbol
        {
            let callee = self.symbol(node.expression());
            if self.primitive_symbol(callee, node.expression().text().as_ref(), None) {
                return true;
            }
        }
        let condition = match node.kind() {
            SyntaxKind::ConditionalExpression => node.condition(),
            SyntaxKind::PrefixUnaryExpression
                if node.operator() == SyntaxKind::ExclamationToken =>
            {
                node.operand()
            }
            _ => Node::NIL,
        };
        if !condition.is_nil()
            && condition.kind() == SyntaxKind::Identifier
            && self.checker.get_symbol_at_location(condition, false).0 == symbol
        {
            return true;
        }
        let mut found = false;
        node.for_each_child(&mut |child| {
            found = self.parameter_needs_js_coercion(child, symbol);
            found
        });
        found
    }

    pub(super) fn guards_array_argument(&mut self, parameter: Node, symbol: u32) -> bool {
        fn condition(lowerer: &mut Lowerer<'_>, node: Node, symbol: u32) -> bool {
            let node = receivers::reference_node(node);
            match node.kind() {
                SyntaxKind::Identifier => lowerer.symbol(node) == symbol,
                SyntaxKind::PrefixUnaryExpression
                    if node.operator() == SyntaxKind::ExclamationToken =>
                {
                    condition(lowerer, node.operand(), symbol)
                }
                SyntaxKind::BinaryExpression
                    if matches!(
                        node.operator_token().kind(),
                        SyntaxKind::AmpersandAmpersandToken | SyntaxKind::BarBarToken
                    ) =>
                {
                    condition(lowerer, node.left(), symbol)
                        || condition(lowerer, node.right(), symbol)
                }
                _ => false,
            }
        }
        let body = parameter.parent().body();
        !body.is_nil()
            && body.kind() == SyntaxKind::Block
            && body.statements().into_iter().any(|stmt| {
                stmt.kind() == SyntaxKind::IfStatement && condition(self, stmt.expression(), symbol)
            })
    }

    fn has_record_presence_guard(&mut self, parameter: Node, symbol: u32) -> bool {
        let body = parameter.parent().body();
        if body.is_nil() || body.kind() != SyntaxKind::Block {
            return false;
        }
        let Some(first) = body.statements().into_iter().next() else {
            return false;
        };
        if first.kind() != SyntaxKind::IfStatement {
            return false;
        }
        let mut condition = receivers::reference_node(first.expression());
        if condition.kind() == SyntaxKind::PrefixUnaryExpression
            && condition.operator() == SyntaxKind::ExclamationToken
        {
            condition = receivers::reference_node(condition.operand());
        }
        condition.kind() == SyntaxKind::Identifier && self.symbol(condition) == symbol
    }

    fn parameter_typeof_other(&mut self, parameter: Node, symbol: u32, ty: &Type) -> bool {
        fn visit_tag(lowerer: &mut Lowerer, node: Node, symbol: u32, tag: &str, found: &mut bool) {
            if *found || node.is_nil() {
                return;
            }
            if node.kind() == SyntaxKind::BinaryExpression
                && matches!(
                    node.operator_token().kind(),
                    SyntaxKind::EqualsEqualsEqualsToken
                        | SyntaxKind::EqualsEqualsToken
                        | SyntaxKind::ExclamationEqualsEqualsToken
                        | SyntaxKind::ExclamationEqualsToken
                )
            {
                let sides = [node.left(), node.right()];
                for (index, side) in sides.iter().enumerate() {
                    let other = sides[1 - index];
                    let side = receivers::reference_node(*side);
                    if side.kind() == SyntaxKind::TypeOfExpression
                        && receivers::reference_node(side.expression()).kind()
                            == SyntaxKind::Identifier
                        && lowerer
                            .checker
                            .get_symbol_at_location(
                                receivers::reference_node(side.expression()),
                                false,
                            )
                            .0
                            == symbol
                        && matches!(
                            other.kind(),
                            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
                        )
                        && other.text() == tag
                    {
                        *found = true;
                        return;
                    }
                }
            }
            node.for_each_child(&mut |child| {
                visit_tag(lowerer, child, symbol, tag, found);
                false
            });
        }
        fn tags(lowerer: &Lowerer, ty: &Type, out: &mut Vec<&'static str>) -> bool {
            let tag = match ty {
                Type::F64 => "number",
                Type::String => "string",
                Type::Bool => "boolean",
                Type::Bigint => "bigint",
                Type::Symbol => "symbol",
                Type::Undefined | Type::Void => "undefined",
                Type::Func { .. } | Type::Classval { .. } => "function",
                Type::Null
                | Type::Record { .. }
                | Type::Object { .. }
                | Type::Array { .. }
                | Type::Map { .. }
                | Type::Set { .. }
                | Type::Bytes { .. }
                | Type::Promise { .. } => "object",
                Type::Union { union_id } => {
                    return lowerer.unions[*union_id]
                        .arms
                        .clone()
                        .iter()
                        .all(|arm| tags(lowerer, arm, out));
                }
                _ => return false,
            };
            if !out.contains(&tag) {
                out.push(tag);
            }
            true
        }
        let mut produced = Vec::new();
        if !tags(self, ty, &mut produced) || symbol == 0 {
            return false;
        }
        let body = parameter.parent().body();
        let mut found = false;
        for tag in [
            "number",
            "string",
            "boolean",
            "bigint",
            "symbol",
            "undefined",
            "function",
            "object",
        ] {
            // A JS string annotation with an explicit typeof fallback can
            // receive undefined through an exported function object.
            if produced.contains(&tag) && !(tag == "string" && *ty == Type::String) {
                continue;
            }
            visit_tag(self, body, symbol, tag, &mut found);
            if found {
                return true;
            }
        }
        false
    }

    pub(super) fn parameter_assigned_null(&mut self, parameter: Node, symbol: u32) -> bool {
        fn visit(lowerer: &mut Lowerer, node: Node, symbol: u32, found: &mut bool) {
            if *found || node.is_nil() {
                return;
            }
            if node.kind() == SyntaxKind::BinaryExpression
                && node.operator_token().kind() == SyntaxKind::EqualsToken
                && node.left().kind() == SyntaxKind::Identifier
                && receivers::reference_node(node.right()).kind() == SyntaxKind::NullKeyword
                && lowerer.checker.get_symbol_at_location(node.left(), false).0 == symbol
            {
                *found = true;
                return;
            }
            node.for_each_child(&mut |child| {
                visit(lowerer, child, symbol, found);
                false
            });
        }
        if symbol == 0 {
            return false;
        }
        let function = parameter.parent();
        let body = function.body();
        let mut found = false;
        visit(self, body, symbol, &mut found);
        found
    }

    pub(super) fn undefined_tag(&self, ty: &Type) -> Option<(usize, usize)> {
        let Type::Union { union_id } = ty else {
            return None;
        };
        self.unions[*union_id]
            .arms
            .iter()
            .position(|a| *a == Type::Undefined)
            .map(|tag| (*union_id, tag))
    }

    #[track_caller]
    pub(super) fn call_arguments(
        &mut self,
        node: Node,
        types: &[Type],
    ) -> Result<Vec<Expr>, String> {
        self.call_arguments_in(node, types, false, false)
    }

    #[track_caller]
    pub(super) fn rest_call_arguments(
        &mut self,
        node: Node,
        types: &[Type],
        rest: bool,
    ) -> Result<Vec<Expr>, String> {
        self.call_arguments_in(node, types, false, rest)
    }

    #[track_caller]
    pub(super) fn method_arguments(
        &mut self,
        node: Node,
        types: &[Type],
    ) -> Result<Vec<Expr>, String> {
        self.call_arguments_in(node, types, true, false)
    }

    #[track_caller]
    pub(super) fn rest_method_arguments(
        &mut self,
        node: Node,
        types: &[Type],
        rest: bool,
    ) -> Result<Vec<Expr>, String> {
        self.call_arguments_in(node, types, true, rest)
    }

    #[track_caller]
    fn call_arguments_in(
        &mut self,
        node: Node,
        types: &[Type],
        preserve_values: bool,
        rest: bool,
    ) -> Result<Vec<Expr>, String> {
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        let first_spread = arguments
            .iter()
            .position(|arg| arg.kind() == SyntaxKind::SpreadElement);
        if let Some(index) = first_spread {
            if !rest {
                if index == 0
                    && arguments.len() == 1
                    && arguments[0].expression().kind() == SyntaxKind::Identifier
                {
                    let source = self.expression(arguments[0].expression())?;
                    if matches!(&source.ty(), Type::Array { elem } if **elem == Type::Dyn) {
                        // A list shorter than the parameters leaves the rest
                        // undefined, as any missing argument is.
                        let source = self.coerce(source, Type::Dyn, node)?;
                        return types
                            .iter()
                            .enumerate()
                            .map(|(position, ty)| {
                                let key = Expr::StrLit {
                                    value: position.to_string(),
                                    r#type: Type::String,
                                    loc: self.loc(node),
                                };
                                let value = self.dynamic_get(node, source.clone(), key);
                                self.coerce(value, ty.clone(), node)
                            })
                            .collect();
                    }
                }
                return Err(self.refuse(node, "iterable call spreads are not ported"));
            }
            if types.is_empty() || index < types.len() - 1 {
                return Err(
                    self.refuse(node, "call spreads before fixed parameters are not ported")
                );
            }
        }
        // `callback(null, 'callback')` where the direct target's own ABI takes
        // fewer parameters (a non-rest JavaScript function cannot observe
        // extras): side-effect-free trailing arguments are simply dropped.
        fn side_effect_free(node: Node) -> bool {
            let node = primitives::primitive_source(node);
            match node.kind() {
                SyntaxKind::NullKeyword
                | SyntaxKind::TrueKeyword
                | SyntaxKind::FalseKeyword
                | SyntaxKind::StringLiteral
                | SyntaxKind::NumericLiteral
                | SyntaxKind::NoSubstitutionTemplateLiteral
                | SyntaxKind::Identifier
                | SyntaxKind::ThisKeyword
                | SyntaxKind::ArrowFunction
                | SyntaxKind::FunctionExpression => true,
                SyntaxKind::ArrayLiteralExpression => {
                    node.elements().into_iter().all(side_effect_free)
                }
                SyntaxKind::ObjectLiteralExpression => {
                    node.properties().into_iter().all(|property| {
                        property.kind() == SyntaxKind::PropertyAssignment
                            && property.name().kind() != SyntaxKind::ComputedPropertyName
                            && side_effect_free(property.initializer())
                    })
                }
                _ => false,
            }
        }
        let droppable_extras = !rest
            && arguments.len() > types.len()
            && parameter_abi::is_javascript(node)
            && arguments[types.len()..].iter().all(|argument| {
                argument.kind() != SyntaxKind::SpreadElement && side_effect_free(*argument)
            });
        let arguments = if droppable_extras {
            arguments[..types.len()].to_vec()
        } else {
            arguments
        };
        if !rest && arguments.len() > types.len() {
            return Err(self.refuse(
                node,
                &format!(
                    "extra native call arguments are not ported ({} supplied for {} ABI slots; preserve_values={preserve_values})",
                    arguments.len(),
                    types.len()
                ),
            ));
        }
        let target = node.expression();
        // Constructor forwarding can synthesize a call without a checker
        // target. Only query call signatures for an actual diagnostic.
        let argument_caller = std::panic::Location::caller();
        let (member_name, receiver_detail) = if !target.is_nil()
            && target.kind() == SyntaxKind::PropertyAccessExpression
        {
            let receiver = target.expression();
            let symbol = self.symbol(receiver);
            let binding = self
                .bindings
                .get(&symbol)
                .or_else(|| self.module_bindings.get(&symbol))
                .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
                .map(|local| local.r#type.clone());
            let projection = self
                .projections
                .get(&declarations::Key::of(receiver))
                .cloned();
            (
                target.name().text().to_string(),
                format!(
                    "receiver={:?}/{:?}, symbol={symbol}, binding={binding:?}, projection={projection:?}",
                    receiver.kind(),
                    receiver.text(),
                ),
            )
        } else {
            (String::new(), "no property receiver".to_string())
        };
        types
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                if rest && index + 1 == types.len() {
                    let Type::Array { elem } = ty else {
                        return Err(self.refuse(node, "rest ABI needs a trailing native array"));
                    };
                    if first_spread.is_some() {
                        return self.array_spread_elements(
                            node,
                            arguments.iter().skip(index).copied().collect(),
                            ty.clone(),
                        );
                    }
                    let elems = arguments
                        .iter()
                        .skip(index)
                        .map(|arg| self.expected_expression(*arg, (**elem).clone()))
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(Expr::ArrayLit {
                        elems,
                        r#type: ty.clone(),
                        loc: self.loc(node),
                    });
                }
                if let Some(arg) = arguments.get(index) {
                    self.expected_call_argument(*arg, ty.clone(), preserve_values)
                } else if *ty == Type::Dyn || self.undefined_tag(ty).is_some() {
                    self.coerce(
                        Expr::UnitLit {
                            unit: "undefined",
                            r#type: Type::Undefined,
                            loc: self.loc(node),
                        },
                        ty.clone(),
                        node,
                    )
                } else {
                    let checked_target = (!target.is_nil() && target.kind() != SyntaxKind::SuperKeyword)
                        .then(|| self.checker.get_type_at_location(target));
                    let checked_arities = checked_target.map(|ty| {
                        self.checker
                            .get_signatures_of_type(ty, source_frontend::prelude::SignatureKind::CALL)
                            .into_iter()
                            .map(|sig| self.checker.sig(sig).parameters.len())
                            .collect::<Vec<_>>()
                    });
                    let message = format!(
                            "missing argument {index} has no native undefined representation for {}; call node {:?}, target {:?}/{:?}.{:?}, checker type {:?}, checker call arities {:?}; {}; argument ABI requested at {}:{}:{}",
                            self.contextual_type_description(ty),
                            node.kind(),
                            (!target.is_nil()).then(|| target.kind()),
                            (!target.is_nil()).then(|| target.text()),
                            member_name,
                            checked_target,
                            checked_arities,
                            receiver_detail,
                            argument_caller.file(),
                            argument_caller.line(),
                            argument_caller.column(),
                        );
                    Err(self.refuse(node, &message))
                }
            })
            .collect()
    }

    pub(super) fn expected_call_argument(
        &mut self,
        argument: Node,
        ty: Type,
        preserve_value: bool,
    ) -> Result<Expr, String> {
        // A JavaScript implementation may accept an unknown value where its
        // declaration names an imported namespace. Pass the shared export
        // snapshot, which also checks that the bindings are stable.
        if ty == Type::Dyn
            && argument.kind() == SyntaxKind::Identifier
            && self.module_namespace(argument)
            && self.native_namespace_binding(argument).is_none()
        {
            let source = self.checker.get_type_at_location(argument);
            if let Some(namespace) = self.namespace_value_type(source)
                && let Some(value) = self.namespace_erased_value(namespace, argument)?
            {
                return Ok(value);
            }
        }
        if preserve_value
            && ty == Type::Dyn
            && matches!(
                argument.kind(),
                SyntaxKind::ObjectLiteralExpression | SyntaxKind::ArrayLiteralExpression
            )
            && let Ok(layout @ (Type::Record { .. } | Type::Array { .. })) = self.ty(argument)
        {
            let value = self.expected_expression(argument, layout)?;
            return self.coerce(value, Type::Dyn, argument);
        }
        self.expected_expression(argument, ty)
    }

    pub(super) fn bind_parameter(
        &mut self,
        node: Option<Node>,
        param: &Param,
    ) -> Result<Vec<Stmt>, String> {
        if let Some(node) = node
            && node.name().kind() == SyntaxKind::ArrayBindingPattern
        {
            if !node.initializer().is_nil() || self.validate_array_pattern(node.name()).is_err() {
                return self.destructuring_parameter(node, param);
            }
            let mut body = self.bind_parameter(None, param)?;
            let incoming = self.locals.last().unwrap().clone();
            body.extend(self.bind_sequence_pattern(
                node.name(),
                self.construction_read(&incoming, node),
                true,
                false,
            )?);
            return Ok(body);
        }
        if let Some(node) = node
            && node.name().kind() == SyntaxKind::ObjectBindingPattern
        {
            return self.bind_object_parameter(node, param);
        }
        let local = Local {
            id: param.local_id.clone(),
            name: param.name.clone(),
            r#type: param.r#type.clone(),
            mutable: true,
            boxed: false,
        };
        self.locals.push(local.clone());
        let Some(node) = node else { return Ok(vec![]) };
        let symbol = self.parameter_symbol(node);
        if param.r#type == Type::Dyn && !node.initializer().is_nil() {
            let value = self.expected_expression(node.initializer(), Type::Dyn)?;
            self.bindings.insert(symbol, local.clone());
            return Ok(vec![Stmt::If {
                cond: Expr::DynTest {
                    value: Box::new(Expr::VarRef {
                        local_id: local.id.clone(),
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    }),
                    test: "undefined".into(),
                    negated: false,
                    r#type: Type::Bool,
                    loc: self.loc(node),
                },
                then: vec![Stmt::Assign {
                    local_id: local.id,
                    initializes_global: false,
                    value,
                    loc: self.loc(node),
                }],
                else_: None,
                loc: self.loc(node),
            }]);
        }

        let Some((union_id, tag)) = self
            .undefined_tag(&param.r#type)
            .filter(|_| !node.initializer().is_nil())
        else {
            if self.optional_storage(&local.r#type) {
                let source = self.checker.get_type_at_location(node.name());
                if !self.source_has_undefined(source) {
                    // A planned/contextual input can be wider than its source
                    // annotation. This also occurs in TypeScript because
                    // method parameters are bivariant: the emitted JavaScript
                    // still receives `undefined` through an optional public
                    // view. Read the live tags until a presence test instead
                    // of projecting the checker's narrower static type.
                    self.var_types.insert(symbol, local.r#type.clone());
                    self.var_defined.remove(&symbol);
                }
            }
            // `callback = null` in the body of a JavaScript function whose
            // parameter ABI is a non-nullable contract (undici's connect is
            // lowered against its published connector type): keep the ABI and
            // bind the name to a nullable local slot seeded from the argument.
            if parameter_abi::is_javascript(node)
                && node.name().kind() == SyntaxKind::Identifier
                && !matches!(local.r#type, Type::Dyn | Type::Null)
                && !matches!(&local.r#type, Type::Union { union_id }
                    if self.unions[*union_id].arms.contains(&Type::Null))
                && self.parameter_assigned_null(node, symbol)
            {
                let arms = match &local.r#type {
                    Type::Union { union_id } => {
                        let mut arms = self.unions[*union_id].arms.clone();
                        arms.push(Type::Null);
                        arms
                    }
                    other => vec![other.clone(), Type::Null],
                };
                if let Some(slot_type) = self.intern_union(arms) {
                    let incoming = Expr::VarRef {
                        local_id: local.id.clone(),
                        r#type: local.r#type.clone(),
                        loc: self.loc(node),
                    };
                    let value = self.coerce(incoming, slot_type.clone(), node)?;
                    let slot = Local {
                        id: format!("{}_nullable", local.id),
                        name: local.name.clone(),
                        r#type: slot_type,
                        mutable: true,
                        boxed: false,
                    };
                    self.locals.push(slot.clone());
                    self.bindings.insert(symbol, slot.clone());
                    return Ok(vec![Stmt::VarDecl {
                        local_id: slot.id,
                        init: value,
                        loc: self.loc(node),
                    }]);
                }
            }
            self.bindings.insert(symbol, local);
            return Ok(vec![]);
        };
        let arms = self.unions[union_id]
            .arms
            .iter()
            .filter(|a| **a != Type::Undefined)
            .cloned()
            .collect::<Vec<_>>();
        // Lower exactly once against the complete call contract. Native builtin
        // result types can be wider than the checker declaration's default type.
        let default = self
            .expected_expression(node.initializer(), param.r#type.clone())
            .map_err(|error| {
                format!(
                    "{error}; while lowering default for parameter {:?} with ABI {}",
                    node.name().text(),
                    self.contextual_type_description(&param.r#type)
                )
            })?;
        let source = self.checker.get_type_at_location(node.initializer());
        let source_flags = self.checker.ty(source).flags;
        // Contextual lowering uses the whole public parameter union, so a
        // definitely-present default can acquire an artificial undefined arm
        // in the IR.  The source type remains the authority here: default
        // initializers only run for an omitted/undefined argument, and a
        // non-any expression whose type excludes undefined produces the
        // defined local binding used by the function body.
        let source_proves_defined = !source_flags.intersects(TypeFlags::ANY | TypeFlags::UNKNOWN)
            && !self.source_has_undefined(source);
        let initializer = node.initializer();
        let native_tty = initializer.kind() == SyntaxKind::PropertyAccessExpression
            && initializer.name().text() == "isTTY"
            && ["stdin", "stdout", "stderr"]
                .iter()
                .any(|stream| self.process_member(initializer.expression(), stream));
        let maybe_undefined =
            self.default_may_be_undefined(&default) && (!source_proves_defined || native_tty);
        let target = if maybe_undefined {
            param.r#type.clone()
        } else {
            self.intern_union(arms.clone())
                .ok_or_else(|| self.refuse(node, "default parameter body type is not ported"))?
        };
        if matches!(target, Type::Null | Type::Undefined) {
            return Err(self.refuse(node, "default parameter needs a non-unit body type"));
        }
        // Bind only after lowering the initializer: earlier parameters are visible;
        // self/later parameters and body declarations remain in their TDZ.
        let default = if maybe_undefined {
            default
        } else {
            self.project_defined_default(default, target.clone(), node)?
        };
        let value = || Expr::VarRef {
            local_id: local.id.clone(),
            r#type: param.r#type.clone(),
            loc: self.loc(node),
        };
        // Projection only reads the immutable incoming slot. Never duplicate a
        // source expression with side effects when translating union tags.
        let mut supplied = if maybe_undefined { Some(value()) } else { None };
        for arm in arms.into_iter().filter(|_| !maybe_undefined) {
            let arm_tag = self.unions[union_id]
                .arms
                .iter()
                .position(|a| *a == arm)
                .unwrap();
            let narrowed = if arm == Type::Null {
                Expr::UnitLit {
                    unit: "null",
                    r#type: Type::Null,
                    loc: self.loc(node),
                }
            } else {
                Expr::UnionNarrow {
                    union_id: format!("u{union_id}"),
                    tag: arm_tag,
                    value: Box::new(value()),
                    r#type: arm,
                    loc: self.loc(node),
                }
            };
            let narrowed = self.coerce(narrowed, target.clone(), node)?;
            supplied = Some(match supplied {
                None => narrowed,
                Some(previous) => Expr::Ternary {
                    cond: Box::new(Expr::UnionIsTag {
                        union_id: format!("u{union_id}"),
                        tag: arm_tag,
                        negated: false,
                        value: Box::new(value()),
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }),
                    then: Box::new(narrowed),
                    else_: Box::new(previous),
                    r#type: target.clone(),
                    loc: self.loc(node),
                },
            });
        }
        let init = Expr::Ternary {
            cond: Box::new(Expr::UnionIsTag {
                union_id: format!("u{union_id}"),
                tag,
                negated: false,
                value: Box::new(value()),
                r#type: Type::Bool,
                loc: self.loc(node),
            }),
            then: Box::new(default),
            else_: Box::new(supplied.expect("nonempty default type")),
            r#type: target.clone(),
            loc: self.loc(node),
        };
        let binding = Local {
            id: format!("v{}", self.locals.len()),
            name: param.name.clone(),
            r#type: target,
            mutable: true,
            boxed: false,
        };
        self.locals.push(binding.clone());
        self.bindings.insert(symbol, binding.clone());
        if maybe_undefined {
            // Preserve native uncertainty across reads/captures until a live
            // presence test or assignment establishes a defined value.
            self.var_types.insert(symbol, binding.r#type.clone());
            self.var_defined.remove(&symbol);
        }
        Ok(vec![Stmt::VarDecl {
            local_id: binding.id,
            init,
            loc: self.loc(node),
        }])
    }
    fn project_defined_default(
        &self,
        value: Expr,
        target: Type,
        node: Node,
    ) -> Result<Expr, String> {
        Ok(match value {
            Expr::UnionWrap { value, .. } => self.coerce(*value, target, node)?,
            Expr::Sequence {
                stmts, result, loc, ..
            } => Expr::Sequence {
                stmts,
                result: Box::new(self.project_defined_default(*result, target.clone(), node)?),
                r#type: target,
                loc,
            },
            Expr::Ternary {
                cond,
                then,
                else_,
                loc,
                ..
            } => Expr::Ternary {
                cond,
                then: Box::new(self.project_defined_default(*then, target.clone(), node)?),
                else_: Box::new(self.project_defined_default(*else_, target.clone(), node)?),
                r#type: target,
                loc,
            },
            value => self.coerce(value, target, node)?,
        })
    }

    fn default_may_be_undefined(&self, value: &Expr) -> bool {
        match value {
            Expr::UnionWrap { value, .. } => self.default_may_be_undefined(value),
            Expr::Sequence { result, .. } => self.default_may_be_undefined(result),
            Expr::Ternary { then, else_, .. } => {
                self.default_may_be_undefined(then) || self.default_may_be_undefined(else_)
            }
            _ => self.default_type_may_be_undefined(&value.ty()),
        }
    }

    fn default_type_may_be_undefined(&self, ty: &Type) -> bool {
        match ty {
            Type::Undefined | Type::Dyn => true,
            Type::Union { union_id } => self.unions[*union_id]
                .arms
                .iter()
                .any(|arm| self.default_type_may_be_undefined(arm)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn generic_rest_with_unrepresentable_collection_remains_refused() {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn(|| {
                let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/fixtures/generic-rest-pick");
                for name in ["weak-map.ts", "set-inspection.ts"] {
                    let input = std::fs::canonicalize(root.join(name)).unwrap();
                    let work = tempfile::Builder::new()
                        .prefix("js-rust-generic-rest-")
                        .tempdir()
                        .unwrap();
                    let error = match crate::frontend::lower(&input, work.path(), None, false) {
                        Ok(_) => panic!("{name}: generic rest must not silently erase collections"),
                        Err(error) => error,
                    };
                    assert!(
                        error.contains("generic source rest parameters"),
                        "{name}: {error}"
                    );
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
