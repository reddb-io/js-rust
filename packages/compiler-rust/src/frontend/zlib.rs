//! The synchronous zlib functions. One byte view, with a literal level for
//! `deflateSync`, compiles to the runtime operation; every other form calls
//! the function value, which checks its arguments as Node does.
use super::*;

impl Lowerer<'_> {
    pub(super) fn zlib_call(&mut self, node: Node, member: &str) -> Result<Expr, String> {
        if let Some(value) = self.zlib_bytes_call(node, member)? {
            return Ok(value);
        }
        let value = self.hosted_call(node, "zlib", member)?;
        self.coerce(value, Type::bytes(), node)
    }

    fn zlib_bytes_call(&mut self, node: Node, member: &str) -> Result<Option<Expr>, String> {
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        let level = match args.as_slice() {
            [_] => None,
            [_, options] if member == "deflateSync" => match self.zlib_literal_level(*options) {
                Some(level) => Some(level),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        if args[0].kind() == SyntaxKind::SpreadElement
            || self.ty(args[0]).ok() != Some(Type::bytes())
        {
            return Ok(None);
        }
        let input = self.expression(args[0])?;
        if input.ty() != Type::bytes() {
            return Ok(None);
        }
        let mut lowered = vec![input];
        let operation = match level {
            Some((node, value)) => {
                lowered.push(Expr::NumLit {
                    value,
                    spelling: None,
                    r#type: Type::F64,
                    loc: self.loc(node),
                });
                "zlib.deflateSyncLevel".to_owned()
            }
            None => format!("zlib.{member}"),
        };
        Ok(Some(Expr::LibCall {
            r#fn: operation,
            args: lowered,
            r#type: Type::bytes(),
            loc: self.loc(node),
        }))
    }

    /// `{ level: 9 }` with a level that needs no check.
    fn zlib_literal_level(&mut self, options: Node) -> Option<(Node, f64)> {
        let options = receivers::reference_node(options);
        if options.kind() != SyntaxKind::ObjectLiteralExpression {
            return None;
        }
        let properties = options.properties().into_iter().collect::<Vec<_>>();
        let [property] = properties.as_slice() else {
            return None;
        };
        if property.kind() != SyntaxKind::PropertyAssignment
            || self.data_property_name(property.name()).as_deref() != Some("level")
        {
            return None;
        }
        let level = receivers::reference_node(property.initializer());
        let value = if level.kind() == SyntaxKind::NumericLiteral {
            level.text().parse::<f64>().ok()
        } else if level.kind() == SyntaxKind::PrefixUnaryExpression
            && level.operator() == SyntaxKind::MinusToken
            && level.operand().kind() == SyntaxKind::NumericLiteral
        {
            level
                .operand()
                .text()
                .parse::<f64>()
                .ok()
                .map(|value| -value)
        } else {
            None
        };
        let value = value.filter(|value| (-1.0..=9.0).contains(value) && value.fract() == 0.0)?;
        Some((level, value))
    }
}
