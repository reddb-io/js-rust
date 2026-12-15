use super::*;

type Needs = BTreeSet<(usize, String)>;
type Value = (String, Scalar);
struct Body<'a, 'c> {
    library: &'a mut Library<'c>,
    owner: usize,
    needs: &'a mut Needs,
    adapter: bool,
    vars: BTreeMap<String, Scalar>,
    immutable: BTreeSet<String>,
    assigned: BTreeSet<String>,
    returns: Option<Scalar>,
    expected: Scalar,
    active: &'a mut BTreeSet<(usize, String)>,
}

fn always_returns(node: Node) -> bool {
    match node.kind() {
        SyntaxKind::ReturnStatement => true,
        SyntaxKind::Block => node.statements().into_iter().any(always_returns),
        SyntaxKind::IfStatement => {
            !node.else_statement().is_nil()
                && always_returns(node.then_statement())
                && always_returns(node.else_statement())
        }
        _ => false,
    }
}

fn static_text(node: Node, text: &mut String, budget: &mut usize) -> Option<()> {
    *budget = budget.checked_sub(1)?;
    let node = primitives::primitive_source(node);
    match node.kind() {
        SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => {
            let part = strings(node.text()).ok()?;
            if text.len().checked_add(part.len())? > 1024 * 1024 {
                return None;
            }
            text.push_str(&part);
            Some(())
        }
        SyntaxKind::BinaryExpression if node.operator_token().kind() == SyntaxKind::PlusToken => {
            static_text(node.left(), text, budget)?;
            static_text(node.right(), text, budget)
        }
        _ => None,
    }
}

fn contains_call(node: Node) -> bool {
    node.kind() == SyntaxKind::CallExpression || node.for_each_child(&mut contains_call)
}

// Only binary and conditional expressions get a leading pair of parentheses
// in expression(). Keep those for precedence when nested inside an operator.
fn standalone(value: &str) -> &str {
    value
        .strip_prefix('(')
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(value)
}

fn qualify(owner: usize, target: &Unit, name: &str) -> String {
    let prefix = if owner == 0 { "" } else { "super::" };
    if target.ident.is_empty() {
        format!("{prefix}{}", ident(name))
    } else {
        format!("{prefix}{}::{}", target.ident, ident(name))
    }
}
pub(super) fn literal(node: Node) -> Option<Value> {
    match node.kind() {
        SyntaxKind::NumericLiteral => {
            let x = source_frontend::jsnum::from_string(&node.text().replace('_', "")).value();
            x.is_finite().then(|| (format!("{x:?}"), Scalar::Number))
        }
        SyntaxKind::TrueKeyword => Some(("true".into(), Scalar::Bool)),
        SyntaxKind::FalseKeyword => Some(("false".into(), Scalar::Bool)),
        SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => {
            strings(node.text())
                .ok()
                .map(|s| (format!("{s:?}.to_owned()"), Scalar::Text))
        }
        _ => None,
    }
}
impl Library<'_> {
    fn binding(
        &self,
        mut owner: usize,
        mut name: String,
        member: Option<&str>,
    ) -> Result<(Target, String), String> {
        let mut seen = BTreeSet::new();
        let mut member = member;
        while let Some(import) = self.units[owner].imports.get(&name) {
            if !seen.insert((owner, name.clone())) {
                return Err("JSRN1200: re-export cycle has no definition".into());
            }
            let key = if import.member == "*" {
                member.take().unwrap_or("default")
            } else {
                import.member.as_str()
            };
            if member.is_some() {
                return Err(format!("JSRN1200: member access on a named import {name}"));
            }
            match &import.target {
                Target::Local(other) => {
                    owner = *other;
                    name = self.units[owner]
                        .exports
                        .get(key)
                        .ok_or_else(|| {
                            format!(
                                "JSRN1200: missing local export {key:?} in {}",
                                self.units[owner].path
                            )
                        })?
                        .clone();
                }
                Target::External(_) => return Ok((import.target.clone(), key.into())),
            }
        }
        if member.is_some() {
            return Err(format!("JSRN1200: unsupported method on {name}"));
        }
        Ok((Target::Local(owner), name))
    }

    pub(super) fn render(&mut self, i: usize, needs: &mut Needs) -> Result<String, String> {
        let unit = &self.units[i];
        let mut out = format!(
            "// Source: {}\n",
            path_for_frontend(
                &unit
                    .relative
                    .with_extension(Path::new(&unit.path).extension().unwrap())
            )
            .escape_default()
        );
        let mut seen = BTreeSet::new();
        for name in unit.functions.keys().chain(unit.constants.keys()) {
            if !seen.insert(ident(name)) {
                return Err(format!("JSRN1200: Rust name collision for {name:?}"));
            }
        }
        if i == 0 {
            for u in self.units.iter().skip(1) {
                if seen.contains(&u.ident) {
                    return Err(format!("JSRN1200: module and item both named {}", u.ident));
                }
            }
        }
        for (name, node) in &unit.constants {
            let Some((mut value, ty)) = literal(*node) else {
                return Err(self.error(i, *node, "module constants must be scalar literals"));
            };
            let ty = if ty == Scalar::Text {
                value.truncate(value.len() - ".to_owned()".len());
                "&str"
            } else {
                ty.rust()
            };
            let access = if unit.exports.values().any(|n| n == name) {
                "pub "
            } else {
                ""
            };
            out.push_str(&format!("{access}const {}: {ty} = {value};\n", ident(name)));
        }
        for (name, key) in &unit.exports {
            let (target, actual) = self.binding(i, key.clone(), None)?;
            let Target::Local(id) = target else {
                return Err(format!(
                    "JSRN1200: cannot re-export external binding {name}"
                ));
            };
            let other = &self.units[id];
            if !other.functions.contains_key(&actual) && !other.constants.contains_key(&actual) {
                return Err(format!("JSRN1200: missing runtime export {name:?}"));
            }
            let public = if name == "default" && i == id {
                actual.as_str()
            } else {
                name.as_str()
            };
            if i != id || public != actual {
                if !seen.insert(ident(public)) {
                    return Err(format!("JSRN1200: duplicate export {public:?}"));
                }
                let path = if i == id {
                    format!("self::{}", ident(&actual))
                } else if i == 0 {
                    format!("self::{}", qualify(i, other, &actual))
                } else {
                    qualify(i, other, &actual)
                };
                if public == actual {
                    out.push_str(&format!("pub use {path};\n"));
                } else {
                    out.push_str(&format!("pub use {path} as {};\n", ident(public)));
                }
            }
        }
        let mut functions = self.units[i]
            .functions
            .values()
            .cloned()
            .collect::<Vec<_>>();
        functions.sort_by_key(|f| f.node.pos());
        for function in functions {
            let mut active = BTreeSet::new();
            out.push_str(&self.render_function(i, function, needs, &mut active)?.0);
        }
        Ok(out)
    }

    fn render_function(
        &mut self,
        i: usize,
        function: FunctionInfo,
        needs: &mut Needs,
        active: &mut BTreeSet<(usize, String)>,
    ) -> Result<Value, String> {
        let key = (i, function.name.clone());
        if !active.insert(key.clone()) {
            return Err(self.error(
                i,
                function.node,
                "recursive return type needs an annotation",
            ));
        }
        let mut b = Body {
            library: self,
            owner: i,
            needs,
            vars: BTreeMap::new(),
            immutable: BTreeSet::new(),
            assigned: BTreeSet::new(),
            adapter: false,
            expected: function.result,
            returns: None,
            active,
        };
        for (name, ty) in &function.args {
            b.bind(name, *ty, function.node)?;
        }
        let node = function.node.body();
        let mut text = String::new();
        if node.kind() == SyntaxKind::Block {
            let mut statements = node.statements().into_iter().peekable();
            while let Some(stmt) = statements.next() {
                if statements.peek().is_none()
                    && stmt.kind() == SyntaxKind::ReturnStatement
                    && !stmt.expression().is_nil()
                {
                    text.push_str(&b.tail(stmt.expression())?);
                } else {
                    text.push_str(&b.statement(stmt)?);
                }
            }
        } else {
            text.push_str(&b.tail(node)?);
        }
        let result = b.returns.unwrap_or(Scalar::Void);
        if result != Scalar::Void && node.kind() == SyntaxKind::Block && !always_returns(node) {
            return Err(b.fail(node, "a scalar function must return on every path"));
        }
        if function.result != Scalar::Unknown && result != function.result {
            return Err(b.fail(node, "inconsistent result type"));
        }
        let mut params = function
            .args
            .iter()
            .map(|(name, ty)| {
                let mutable = if b.assigned.contains(name) {
                    "mut "
                } else {
                    ""
                };
                format!("{mutable}{}: {}", ident(name), ty.rust())
            })
            .collect::<Vec<_>>();
        if b.adapter {
            let prefix = if i == 0 { "" } else { "super::" };
            params.insert(0, format!("__deps: &impl {prefix}Dependencies"));
            b.needs.insert(key.clone());
        }
        b.active.remove(&key);
        let unit = &mut b.library.units[i];
        unit.functions.get_mut(&function.name).unwrap().result = result;
        let access = if unit.exports.values().any(|name| name == &function.name) {
            "pub "
        } else {
            ""
        };
        let ret = if result == Scalar::Void {
            String::new()
        } else {
            format!(" -> {}", result.rust())
        };
        let name = ident(&function.name);
        Ok((
            format!(
                "\n{access}fn {name}({}){ret} {{\n{}}}\n",
                params.join(", "),
                block(&text)
            ),
            result,
        ))
    }
}

impl Body<'_, '_> {
    fn fail(&self, node: Node, reason: &str) -> String {
        self.library.error(self.owner, node, reason)
    }
    fn bind(&mut self, name: &str, ty: Scalar, node: Node) -> Result<(), String> {
        let unit = &self.library.units[self.owner];
        if self
            .vars
            .keys()
            .chain(unit.constants.keys())
            .chain(unit.functions.keys())
            .chain(unit.imports.keys())
            .any(|x| ident(x) == ident(name))
        {
            return Err(self.fail(node, "duplicate or shadowed Rust binding"));
        }
        self.vars.insert(name.into(), ty);
        Ok(())
    }
    fn record_return(&mut self, ty: Scalar, node: Node) -> Result<(), String> {
        if self.returns.is_some_and(|r| r != ty) {
            return Err(self.fail(node, "mixed return types require manual conversion"));
        }
        self.returns = Some(ty);
        Ok(())
    }
    fn tail(&mut self, expr: Node) -> Result<String, String> {
        let (value, ty) = self.expression(expr)?;
        self.record_return(ty, expr)?;
        Ok(standalone(value.strip_suffix(".clone()").unwrap_or(&value)).to_owned())
    }
    fn statement(&mut self, node: Node) -> Result<String, String> {
        Ok(match node.kind() {
            SyntaxKind::ReturnStatement => {
                if node.expression().is_nil() {
                    self.record_return(Scalar::Void, node)?;
                    "return;\n".into()
                } else {
                    let (x, t) = self.expression(node.expression())?;
                    self.record_return(t, node)?;
                    format!("return {};\n", standalone(&x))
                }
            }
            SyntaxKind::VariableStatement => {
                let list = node.declaration_list();
                if !list.flags().intersects(NodeFlags::CONST | NodeFlags::LET) {
                    return Err(self.fail(node, "use block-scoped local declarations"));
                }
                let mut out = String::new();
                for d in list.declarations().nodes() {
                    if d.name().kind() != SyntaxKind::Identifier || d.initializer().is_nil() {
                        return Err(self.fail(d, "expected an initialized local"));
                    }
                    let name = d.name().text();
                    let (value, ty) = self.expression(d.initializer())?;
                    self.bind(name, ty, d)?;
                    let mutable = if list.flags().intersects(NodeFlags::LET) {
                        "mut "
                    } else {
                        self.immutable.insert(name.into());
                        ""
                    };
                    out.push_str(&format!(
                        "let {mutable}{} = {};\n",
                        ident(name),
                        standalone(&value)
                    ));
                }
                out
            }
            SyntaxKind::ExpressionStatement => {
                let n = node.expression();
                if n.kind() == SyntaxKind::BinaryExpression
                    && n.left().kind() == SyntaxKind::Identifier
                {
                    let op = match n.operator_token().kind() {
                        SyntaxKind::EqualsToken => "=",
                        SyntaxKind::PlusEqualsToken => "+=",
                        SyntaxKind::MinusEqualsToken => "-=",
                        SyntaxKind::AsteriskEqualsToken => "*=",
                        SyntaxKind::SlashEqualsToken => "/=",
                        _ => return Err(self.fail(node, "unsupported assignment")),
                    };
                    let name = n.left().text();
                    if self.immutable.contains(name) {
                        return Err(self.fail(n, "assignment to constant"));
                    }
                    self.assigned.insert(name.into());
                    let (rhs, t) = self.expression(n.right())?;
                    if self.vars.get(name) != Some(&t) || (op != "=" && t != Scalar::Number) {
                        return Err(self.fail(n, "assignment type mismatch"));
                    }
                    format!("{} {op} {};\n", ident(name), standalone(&rhs))
                } else if n.kind() == SyntaxKind::CallExpression {
                    format!("{};\n", self.expression(n)?.0)
                } else {
                    return Err(self.fail(n, "unsupported expression statement"));
                }
            }
            SyntaxKind::IfStatement => {
                let (condition, t) = self.expression(node.expression())?;
                if t != Scalar::Bool {
                    return Err(self.fail(node, "if requires a boolean condition"));
                }
                let mut out = format!(
                    "if {} {{\n{}}}",
                    standalone(&condition),
                    block(&self.statement(node.then_statement())?)
                );
                if !node.else_statement().is_nil() {
                    out.push_str(&format!(
                        " else {{\n{}}}",
                        block(&self.statement(node.else_statement())?)
                    ));
                }
                out.push('\n');
                out
            }
            SyntaxKind::Block => {
                let vars = self.vars.clone();
                let immutable = self.immutable.clone();
                let mut text = String::new();
                for s in node.statements() {
                    text.push_str(&self.statement(s)?);
                }
                self.vars = vars;
                self.immutable = immutable;
                if node.parent().kind() == SyntaxKind::IfStatement {
                    text
                } else {
                    format!("{{\n{}}}\n", block(&text))
                }
            }
            SyntaxKind::EmptyStatement => String::new(),
            _ => return Err(self.fail(node, &format!("unsupported statement {:?}", node.kind()))),
        })
    }

    fn expression(&mut self, node: Node) -> Result<Value, String> {
        let n = primitives::primitive_source(node);
        if let Some(value) = literal(n) {
            return Ok(value);
        }
        match n.kind() {
            SyntaxKind::Identifier => {
                let name = n.text();
                if let Some(&ty) = self.vars.get(name) {
                    let suffix = if ty == Scalar::Text { ".clone()" } else { "" };
                    return Ok((format!("{}{suffix}", ident(name)), ty));
                }
                let (target, key) = self.library.binding(self.owner, name.into(), None)?;
                if let Target::Local(i) = target {
                    let u = &self.library.units[i];
                    if let Some(&constant) = u.constants.get(&key)
                        && let Some((_, ty)) = literal(constant)
                    {
                        let suffix = if ty == Scalar::Text {
                            ".to_owned()"
                        } else {
                            ""
                        };
                        let path = if i == self.owner {
                            ident(&key)
                        } else {
                            qualify(self.owner, u, &key)
                        };
                        return Ok((format!("{path}{suffix}"), ty));
                    }
                }
                Err(self.fail(n, &format!("unsupported value {name:?}")))
            }
            SyntaxKind::TemplateExpression => {
                let mut template = strings(n.head().text())?
                    .replace('{', "{{")
                    .replace('}', "}}");
                let mut args = Vec::new();
                for span in n.template_spans().nodes() {
                    let (x, ty) = self.expression(span.expression())?;
                    if ty == Scalar::Void {
                        return Err(self.fail(span, "void in template"));
                    }
                    args.push(
                        standalone(&x)
                            .strip_suffix(".clone()")
                            .unwrap_or(standalone(&x))
                            .to_owned(),
                    );
                    template.push_str("{}");
                    template.push_str(
                        &strings(span.literal().text())?
                            .replace('{', "{{")
                            .replace('}', "}}"),
                    );
                }
                Ok((
                    format!("format!({template:?}, {})", args.join(", ")),
                    Scalar::Text,
                ))
            }
            SyntaxKind::BinaryExpression => {
                let (a, left) = self.expression(n.left())?;
                let (b, right) = self.expression(n.right())?;
                let op = n.operator_token().kind();
                if op == SyntaxKind::PlusToken
                    && (left == Scalar::Text || right == Scalar::Text)
                    && left != Scalar::Void
                    && right != Scalar::Void
                {
                    return Ok((format!("format!(\"{{}}{{}}\", {a}, {b})"), Scalar::Text));
                }
                if left != right || left == Scalar::Void {
                    return Err(self.fail(n, "mixed operands require explicit conversion"));
                }
                if left == Scalar::Number && op == SyntaxKind::AsteriskAsteriskToken {
                    return Ok((format!("f64::powf({a}, {b})"), Scalar::Number));
                }
                let (token, ty) = match op {
                    SyntaxKind::EqualsEqualsEqualsToken => ("==", Scalar::Bool),
                    SyntaxKind::ExclamationEqualsEqualsToken => ("!=", Scalar::Bool),
                    SyntaxKind::AmpersandAmpersandToken if left == Scalar::Bool => {
                        ("&&", Scalar::Bool)
                    }
                    SyntaxKind::BarBarToken if left == Scalar::Bool => ("||", Scalar::Bool),
                    SyntaxKind::LessThanToken if left == Scalar::Number => ("<", Scalar::Bool),
                    SyntaxKind::GreaterThanToken if left == Scalar::Number => (">", Scalar::Bool),
                    SyntaxKind::LessThanEqualsToken if left == Scalar::Number => {
                        ("<=", Scalar::Bool)
                    }
                    SyntaxKind::GreaterThanEqualsToken if left == Scalar::Number => {
                        (">=", Scalar::Bool)
                    }
                    _ if left == Scalar::Number => {
                        let op = numeric_binary::numeric_operator(op)
                            .filter(|s| matches!(*s, "+" | "-" | "*" | "/" | "%"))
                            .ok_or_else(|| self.fail(n, "unsupported numeric operator"))?;
                        (op, Scalar::Number)
                    }
                    _ => return Err(self.fail(n, "unsupported binary operator")),
                };
                Ok((format!("({a} {token} {b})"), ty))
            }
            SyntaxKind::PrefixUnaryExpression => {
                let (x, t) = self.expression(n.operand())?;
                match (n.operator(), t) {
                    (SyntaxKind::MinusToken, Scalar::Number) => Ok((format!("-({x})"), t)),
                    (SyntaxKind::ExclamationToken, Scalar::Bool) => Ok((format!("!({x})"), t)),
                    _ => Err(self.fail(n, "unsupported unary operator")),
                }
            }
            SyntaxKind::ConditionalExpression => {
                let (cond, t) = self.expression(n.condition())?;
                let (a, left) = self.expression(n.when_true())?;
                let (b, right) = self.expression(n.when_false())?;
                if t != Scalar::Bool || left != right {
                    return Err(self.fail(n, "conditional type mismatch"));
                }
                Ok((
                    format!(
                        "(if {} {{ {} }} else {{ {} }})",
                        standalone(&cond),
                        standalone(&a),
                        standalone(&b)
                    ),
                    left,
                ))
            }
            SyntaxKind::PropertyAccessExpression
                if n.name().text() == "length"
                    && !n.flags().intersects(NodeFlags::OPTIONAL_CHAIN) =>
            {
                let (value, ty) = self.expression(n.expression())?;
                if ty != Scalar::Text {
                    return Err(self.fail(n, "only string length is supported"));
                }
                let value = value.strip_suffix(".clone()").unwrap_or(&value);
                Ok((
                    format!("({value}.encode_utf16().count() as f64)"),
                    Scalar::Number,
                ))
            }
            SyntaxKind::CallExpression => self.call(n),
            _ => Err(self.fail(n, &format!("unsupported expression {:?}", n.kind()))),
        }
    }

    fn call(&mut self, node: Node) -> Result<Value, String> {
        let callee = primitives::primitive_source(node.expression());
        if (node.flags() | callee.flags()).intersects(NodeFlags::OPTIONAL_CHAIN) {
            return Err(self.fail(node, "optional call"));
        }
        if callee.kind() == SyntaxKind::PropertyAccessExpression {
            let receiver = primitives::primitive_source(callee.expression());
            if receiver.kind() != SyntaxKind::Identifier
                || self.vars.contains_key(receiver.text())
                || self.library.units[self.owner]
                    .constants
                    .contains_key(receiver.text())
            {
                let (value, ty) = self.expression(receiver)?;
                let value = value.strip_suffix(".clone()").unwrap_or(&value);
                if ty != Scalar::Text {
                    return Err(self.fail(node, "unsupported scalar method"));
                }
                let args = node.arguments().into_iter().collect::<Vec<_>>();
                let method = match (callee.name().text(), args.as_slice()) {
                    ("toUpperCase", []) => "to_uppercase",
                    ("toLowerCase", []) => "to_lowercase",
                    ("startsWith", [_]) => "starts_with",
                    ("endsWith", [_]) => "ends_with",
                    ("includes", [_]) => "contains",
                    _ => return Err(self.fail(node, "unsupported string method")),
                };
                if let [arg] = args.as_slice() {
                    let (arg, ty) = self.expression(*arg)?;
                    if ty != Scalar::Text {
                        return Err(self.fail(node, "expected a string argument"));
                    }
                    let arg = arg.strip_suffix(".clone()").unwrap_or(&arg);
                    return Ok((format!("{value}.{method}(&{arg})"), Scalar::Bool));
                }
                return Ok((format!("{value}.{method}()"), Scalar::Text));
            }
        }
        let (base, member) = match callee.kind() {
            SyntaxKind::Identifier => (callee, None),
            SyntaxKind::PropertyAccessExpression
                if callee.expression().kind() == SyntaxKind::Identifier =>
            {
                (callee.expression(), Some(callee.name().text()))
            }
            _ => return Err(self.fail(node, "indirect call requires a binary build")),
        };
        if self.vars.contains_key(base.text()) {
            return Err(self.fail(base, "calling a local value is unsupported"));
        }
        if base.text() == "eval"
            && member.is_none()
            && !self.library.units[self.owner].imports.contains_key("eval")
            && commonjs::ambient(self.library.checker, base)
        {
            let mut text = String::new();
            if node.arguments().len() != 1
                || static_text(node.arguments().get(0), &mut text, &mut 512).is_none()
            {
                return Err(self.fail(node, "eval requires build-time string literals"));
            }
            return static_eval::with_expression(text, |expr| {
                // A detached eval AST has no type-checker symbols. Never
                // dispatch a call or inspect its type using these nodes.
                if contains_call(expr) {
                    return Err(self.fail(node, "calls inside eval require manual migration"));
                }
                self.expression(expr)
            })
            .map_err(|msg| self.fail(node, msg))?;
        }
        let mut args = Vec::new();
        let mut types = Vec::new();
        for arg in node.arguments() {
            let (value, ty) = self.expression(arg)?;
            if ty == Scalar::Void {
                return Err(self.fail(arg, "void argument"));
            }
            args.push(standalone(&value).to_owned());
            types.push(ty);
        }
        if base.text() == "Math"
            && !self.library.units[self.owner].imports.contains_key("Math")
            && commonjs::ambient(self.library.checker, base)
        {
            let name = match member {
                Some(s @ ("sqrt" | "abs" | "floor" | "ceil" | "trunc" | "sin" | "cos"))
                    if types == [Scalar::Number] =>
                {
                    s
                }
                Some("pow") if types == [Scalar::Number, Scalar::Number] => "powf",
                _ => return Err(self.fail(node, "unsupported Math function")),
            };
            return Ok((format!("f64::{name}({})", args.join(", ")), Scalar::Number));
        }
        let (target, name) = self
            .library
            .binding(self.owner, base.text().into(), member)?;
        let (path, result) = match target {
            Target::Local(i) => {
                let func = self.library.units[i]
                    .functions
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| self.fail(node, &format!("unknown function {name:?}")))?;
                if !func.args.iter().map(|(_, t)| *t).eq(types) {
                    return Err(
                        self.fail(node, &format!("argument types for {name} require review"))
                    );
                }
                let ty = if func.result == Scalar::Unknown {
                    self.library
                        .render_function(i, func, self.needs, self.active)?
                        .1
                } else {
                    func.result
                };
                if self.needs.contains(&(i, name.clone())) {
                    self.adapter = true;
                    args.insert(0, "__deps".into());
                }
                let path = if self.owner == i {
                    ident(&name)
                } else {
                    qualify(self.owner, &self.library.units[i], &name)
                };
                (path, ty)
            }
            Target::External(package) => {
                self.adapter = true;
                let checker = &mut *self.library.checker;
                let ty = checker.get_type_at_location(node);
                let mut result = scalar(checker, ty);
                if result == Scalar::Unknown {
                    if !ty.is_nil() && !checker.ty(ty).flags.intersects(TypeFlags::ANY) {
                        return Err(self.fail(node, "non-scalar external return type"));
                    }
                    result = match self.expected {
                        Scalar::Unknown | Scalar::Void => Scalar::Number,
                        other => other,
                    };
                    self.library.assumptions.insert(format!(
                        "External call {package:?}.{name:?} assumes {}.",
                        result.rust()
                    ));
                }
                let key = (package.clone(), name.clone());
                let method = if let Some((method, prior, ret)) = self.library.contracts.get(&key) {
                    if prior != &types || *ret != result {
                        return Err(self.fail(node, "conflicting external signatures"));
                    }
                    method.clone()
                } else {
                    let method = ident(&format!("{package}_{name}"));
                    if self
                        .library
                        .contracts
                        .values()
                        .any(|(m, _, _)| m == &method)
                    {
                        return Err(self.fail(node, "external adapter name collision"));
                    }
                    self.library
                        .contracts
                        .insert(key, (method.clone(), types, result));
                    method
                };
                (format!("__deps.{method}"), result)
            }
        };
        Ok((format!("{path}({})", args.join(", ")), result))
    }
}
