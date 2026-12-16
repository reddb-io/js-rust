//! Profile-guided Function construction. Profiles are trusted source inputs.
//! Never run a project to discover them. Generate a separate ES module so
//! constructor bodies do not accidentally capture locals at the call site.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use std::io::Read;

const MISS: &str = "Dynamic Function construction is unavailable without a JavaScript engine";

pub(super) fn prepare(path: &Path, work: &Path) -> Result<String, String> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("JSRN0001: function profile: {e}"))?;
    if bytes.len() > LIMIT {
        return Err("JSRN0001: function profile exceeds 4 MiB".into());
    }
    let rows: Vec<Vec<String>> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("JSRN0001: invalid function profile: {e}"))?;
    if rows.is_empty() || rows.len() > 512 {
        return Err("JSRN0001: expected 1..512 function samples up to 4 MiB".into());
    }
    let mut groups = BTreeMap::<usize, BTreeSet<Vec<String>>>::new();
    for args in rows {
        let Some((body, params)) = args.split_last() else {
            return Err("JSRN0001: missing function body".into());
        };
        if params.is_empty()
            || params.len() > 32
            || params.iter().any(|p| {
                let mut chars = p.bytes();
                !matches!(chars.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$'))
                    || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$'))
            })
        {
            return Err("JSRN0001: function profiles require 1..32 simple parameter names".into());
        }
        // Require one complete expression, including both closing delimiters.
        // The execution checker below also diagnoses malformed source.
        let source = format!("(function({}){{\n{body}\n}})", params.join(","));
        fn uses_selector(node: Node) -> bool {
            if node.kind() == SyntaxKind::Identifier && node.text().starts_with("__jsrust_") {
                return true;
            }
            let mut found = false;
            node.for_each_child(&mut |child| {
                found = uses_selector(child);
                found
            });
            found
        }
        let valid = static_eval::with_expression(source, |expression| {
            expression.kind() == SyntaxKind::ParenthesizedExpression
                && expression.expression().kind() == SyntaxKind::FunctionExpression
                && !uses_selector(expression)
        })
        .unwrap_or(false);
        if !valid {
            return Err("JSRN0001: invalid function profile body".into());
        }
        groups.entry(args.len()).or_default().insert(args);
    }
    let mut source = String::new();
    for (arity, rows) in groups {
        let params = (0..arity)
            .map(|n| format!("__jsrust_arg_{n}"))
            .collect::<Vec<_>>();
        writeln!(
            source,
            "export function __jsrust_select_{arity}({}) {{",
            params.join(",")
        )
        .unwrap();
        for row in rows {
            let (body, names) = row.split_last().unwrap();
            let conditions = params
                .iter()
                .zip(&row)
                .map(|(name, value)| {
                    format!("{name} === {}", serde_json::to_string(value).unwrap())
                })
                .collect::<Vec<_>>();
            writeln!(
                source,
                "if ({}) return function({}) {{\n{body}\n}};",
                conditions.join(" && "),
                names.join(",")
            )
            .unwrap();
        }
        writeln!(source, "throw new TypeError({MISS:?});\n}}").unwrap();
    }
    let file = work.join("function-profile.mjs");
    std::fs::write(&file, source).map_err(|e| format!("JSRN0001: function profile: {e}"))?;
    Ok(path_for_frontend(&file))
}

impl Lowerer<'_> {
    pub(super) fn register_profile(&mut self, path: &str) -> Result<(), String> {
        let file = program::source_files()
            .into_iter()
            .find(|file| source_file_info(*file).file_name == path)
            .ok_or("JSRN0002: missing function profile module")?;
        self.inventory(&[file]);
        for statement in file.statements() {
            if statement.kind() != SyntaxKind::FunctionDeclaration || statement.name().is_nil() {
                return Err("JSRN0001: invalid function profile declaration".into());
            }
            let symbol = self.symbol(statement.name());
            if symbol == 0
                || self
                    .profile_dispatchers
                    .insert(statement.parameters().len(), symbol)
                    .is_some()
            {
                return Err("JSRN0001: invalid function profile selector".into());
            }
        }
        Ok(())
    }

    pub(super) fn profiled_function(
        &mut self,
        node: Node,
        symbol: u32,
        arguments: &[Node],
    ) -> Result<Expr, String> {
        let signature = self
            .request_function_context(
                symbol,
                node,
                functions::UseKind::Call,
                Some(Type::Func {
                    params: vec![Type::Dyn; arguments.len()],
                    ret: Box::new(Type::Dyn),
                    rest: false,
                }),
                None,
            )?
            .ok_or("JSRN0002: missing function profile selector")?;
        let mut args = Vec::new();
        for &arg in arguments {
            let value = self.expression(arg)?;
            args.push(self.coerce(value, Type::Dyn, arg)?);
        }
        Ok(Expr::Call {
            callee: signature.name,
            args,
            r#type: signature.return_type,
            loc: self.loc(node),
        })
    }
}
