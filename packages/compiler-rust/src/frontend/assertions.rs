//! Direct Node assert calls keep their native module provenance and truthiness.
use super::*;

impl Lowerer<'_> {
    pub(super) fn node_assert_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        let module = if callee.kind() == SyntaxKind::Identifier {
            self.native_namespace(callee)
        } else if callee.kind() == SyntaxKind::PropertyAccessExpression
            && callee.name().text() == "ok"
        {
            self.native_namespace(callee.expression())
        } else {
            None
        };
        if !matches!(module, Some("assert" | "assert/strict")) {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if arguments.is_empty()
            || arguments.len() > 2
            || arguments
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Err(self.refuse(
                node,
                "node:assert ok requires a value and optional string message",
            ));
        }
        let condition = self.expression(arguments[0])?;
        let condition = self.coerce(condition, Type::Dyn, arguments[0])?;
        let message = if let Some(message) = arguments.get(1) {
            self.expected_expression(*message, Type::String)?
        } else {
            // Node quotes the failing call's source; a single-line call is
            // reproduced exactly (multi-line indentation folding is not).
            let file = source_frontend::prelude::get_source_file_of_node(node);
            let text = source_frontend::prelude::source_file_text(file);
            let start =
                source_frontend::prelude::get_token_pos_of_node(node, file, false).max(0) as usize;
            let end = node.end().max(0) as usize;
            let value = match text.get(start..end) {
                Some(code) if !code.contains('\n') => {
                    format!("The expression evaluated to a falsy value:\n\n  {code}\n")
                }
                _ => "The expression evaluated to a falsy value".into(),
            };
            Expr::StrLit {
                value,
                r#type: Type::String,
                loc: self.loc(node),
            }
        };
        Ok(Some(Expr::LibCall {
            r#fn: "assert.ok".into(),
            args: vec![condition, message],
            r#type: Type::Void,
            loc: self.loc(node),
        }))
    }
}
