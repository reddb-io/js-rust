//! Splits very large generated functions.
//!
//! A bundled module is one JavaScript function that can declare thousands of
//! variables and statements. rustc keeps sets of all locals for all blocks of a
//! function, so its memory grows with the product of both. The locals of such a
//! function move to a frame, and its statements to functions that borrow the
//! frame. Order, types and values stay the same.
use rustc_lexer::{TokenKind as K, tokenize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Functions below this size are not worth a frame.
pub(super) const LIMIT: usize = 128 * 1024;
const PART: usize = 32 * 1024;
const FIELDS: usize = 256;
const FRAME: &str = "native_frame";

#[derive(Clone, Copy)]
struct Token {
    kind: K,
    start: usize,
    end: usize,
}

struct Code<'a> {
    text: &'a str,
    tokens: Vec<Token>,
}

impl<'a> Code<'a> {
    fn new(text: &'a str) -> Self {
        let mut offset = 0;
        let tokens = tokenize(text)
            .filter_map(|token| {
                let start = offset;
                offset += token.len;
                let trivia = matches!(
                    token.kind,
                    K::Whitespace | K::LineComment | K::BlockComment { .. }
                );
                (!trivia).then_some(Token {
                    kind: token.kind,
                    start,
                    end: offset,
                })
            })
            .collect();
        Self { text, tokens }
    }

    fn word(&self, index: usize) -> &'a str {
        self.tokens
            .get(index)
            .map_or("", |token| &self.text[token.start..token.end])
    }

    fn kind(&self, index: usize) -> Option<K> {
        self.tokens.get(index).map(|token| token.kind)
    }

    fn idents(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = &'a str> + '_ {
        range
            .filter(|index| self.kind(*index) == Some(K::Ident))
            .map(|index| self.word(index))
    }

    fn slice(&self, range: &std::ops::Range<usize>) -> &'a str {
        &self.text[self.tokens[range.start].start..self.tokens[range.end - 1].end]
    }

    /// The statements between two token positions. Neighbours may stay in one
    /// piece where the boundary is not certain.
    fn statements(&self, body: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
        let mut result = Vec::new();
        let mut start = body.start;
        let mut depth = 0;
        for index in body.clone() {
            match self.tokens[index].kind {
                K::OpenBrace | K::OpenParen | K::OpenBracket => depth += 1,
                K::CloseBrace | K::CloseParen | K::CloseBracket => depth -= 1,
                _ => {}
            }
            if depth != 0 {
                continue;
            }
            let ends = match self.tokens[index].kind {
                K::Semi => true,
                K::CloseBrace => {
                    let block =
                        matches!(self.tokens[start].kind, K::OpenBrace | K::Lifetime { .. })
                            || matches!(
                                self.word(start),
                                "if" | "match" | "loop" | "while" | "for"
                            );
                    let next = index + 1;
                    block
                        && (next == body.end
                            // The first `{` of a condition can also be a block.
                            || (self.tokens[start].kind == K::OpenBrace
                                && self.kind(next) == Some(K::OpenBrace))
                            || matches!(self.kind(next), Some(K::Lifetime { .. }))
                            || (self.kind(next) == Some(K::Ident)
                                && !matches!(self.word(next), "else" | "as")))
                }
                _ => false,
            };
            if ends {
                result.push(start..index + 1);
                start = index + 1;
            }
        }
        if start < body.end {
            result.push(start..body.end);
        }
        result
    }
}

/// `let [mut] name[: type] = value;`
struct Binding<'a> {
    name: &'a str,
    r#type: Option<&'a str>,
    value: std::ops::Range<usize>,
}

fn binding<'a>(code: &Code<'a>, statement: &std::ops::Range<usize>) -> Option<Binding<'a>> {
    if code.word(statement.start) != "let" {
        return None;
    }
    let name = statement.start + 1 + usize::from(code.word(statement.start + 1) == "mut");
    if code.kind(name) != Some(K::Ident) {
        return None;
    }
    let equals = (name + 1..statement.end).find(|index| code.kind(*index) == Some(K::Eq))?;
    let r#type = match equals - name {
        1 => None,
        _ if code.kind(name + 1) == Some(K::Colon) => Some(code.slice(&(name + 2..equals))),
        _ => return None,
    };
    let value = equals + 1..statement.end - 1;
    (!value.is_empty() && code.kind(statement.end - 1) == Some(K::Semi)).then_some(Binding {
        name: code.word(name),
        r#type,
        value,
    })
}

/// Splits the function in `text`. The error says which form is not covered.
pub(super) fn split(text: &str) -> Result<String, String> {
    let code = Code::new(text);
    let open = (0..code.tokens.len())
        .find(|index| code.kind(*index) == Some(K::OpenBrace))
        .ok_or("no body")?;
    let close = code.tokens.len() - 1;
    if code.word(0) != "fn" || code.kind(close) != Some(K::CloseBrace) {
        return Err("not a function".into());
    }
    let name = code.word(1);
    let header = &text[..code.tokens[open].start];
    let signature = syn::parse_str::<syn::ItemFn>(&format!("{header}{{}}"))
        .map_err(|error| error.to_string())?
        .sig;
    // Parameters and captures come first in the frame.
    let mut parameters = Vec::new();
    for input in &signature.inputs {
        let syn::FnArg::Typed(input) = input else {
            return Err("a receiver".into());
        };
        let syn::Pat::Ident(pattern) = &*input.pat else {
            return Err("a parameter pattern".into());
        };
        let ty = &input.ty;
        parameters.push((pattern.ident.to_string(), quote::quote!(#ty).to_string()));
    }
    let statements = code.statements(open + 1..close);
    let mut prologue = String::new();
    let mut names = parameters
        .iter()
        .map(|(name, _)| (name.clone(), format!("{FRAME}.{name}")))
        .collect::<HashMap<_, _>>();
    let mut fields = Vec::<(&str, &str, &str)>::new();
    let mut first = 0;
    for statement in &statements {
        let Some(found) = binding(&code, statement) else {
            break;
        };
        let Some(ty) = found.r#type else {
            // The guard of the source stack, or a captured parameter's cell.
            if let Some((_, ty)) = parameters.iter_mut().find(|(name, _)| name == found.name) {
                if code.slice(&found.value) != format!("native_cell({})", found.name) {
                    return Err(format!("{} is bound again", found.name));
                }
                *ty = format!("runtime::Gc<NativeCell<{ty}>>");
            } else if found.name != "_source_frame" {
                break;
            }
            writeln!(prologue, "{}", code.slice(statement)).unwrap();
            first += 1;
            continue;
        };
        // Initial values are constants. Anything else runs in its place.
        if code
            .idents(found.value.clone())
            .any(|word| names.contains_key(word))
            || names.contains_key(found.name)
        {
            break;
        }
        let group = fields.len() / FIELDS;
        names.insert(
            found.name.to_string(),
            format!("{FRAME}.s{group}.{}", found.name),
        );
        fields.push((found.name, ty, code.slice(&found.value)));
        first += 1;
    }
    let statements = &statements[first..];
    // Statements that must stay in the function: they leave it, or they bind a
    // name that later statements read.
    let mut parts = Vec::<(bool, Vec<std::ops::Range<usize>>)>::new();
    let mut index = 0;
    while index < statements.len() {
        let mut end = index + 1;
        let mut bound = HashSet::new();
        let mut at = index;
        while at < end {
            if code.word(statements[at].start) == "let" {
                let found = binding(&code, &statements[at]).ok_or_else(|| {
                    format!("a binding: {}", excerpt(code.slice(&statements[at])))
                })?;
                bound.insert(found.name);
                let last = statements
                    .iter()
                    .rposition(|statement| {
                        code.idents(statement.clone())
                            .any(|word| bound.contains(word))
                    })
                    .expect("the binding itself");
                end = end.max(last + 1);
            }
            at += 1;
        }
        let group = statements[index..end].to_vec();
        let inline = group.iter().any(|statement| {
            code.idents(statement.clone())
                .any(|word| matches!(word, "return" | "await"))
                || !matches!(code.kind(statement.end - 1), Some(K::Semi | K::CloseBrace))
        }) || (end == statements.len()
            && code.kind(statements[end - 1].end - 1) != Some(K::Semi));
        parts.push((inline, group));
        index = end;
    }
    let mut output = String::new();
    let groups = fields.len().div_ceil(FIELDS);
    for (group, fields) in fields.chunks(FIELDS).enumerate() {
        writeln!(output, "struct NativeFrame{group}_{name} {{").unwrap();
        for (name, ty, _) in fields {
            writeln!(output, "{name}: {ty},").unwrap();
        }
        writeln!(output, "}}\nfn native_frame_{group}_{name}() -> NativeFrame{group}_{name} {{\nNativeFrame{group}_{name} {{").unwrap();
        for (name, _, value) in fields {
            writeln!(output, "{name}: {value},").unwrap();
        }
        output.push_str("}\n}\n");
    }
    writeln!(output, "struct NativeFrame_{name} {{").unwrap();
    for (name, ty) in &parameters {
        writeln!(output, "{name}: {ty},").unwrap();
    }
    for group in 0..groups {
        writeln!(output, "s{group}: NativeFrame{group}_{name},").unwrap();
    }
    output.push_str("}\n");
    let mut body = format!("{header}{{\n{prologue}let {FRAME} = &mut NativeFrame_{name} {{ ");
    for (name, _) in &parameters {
        write!(body, "{name}, ").unwrap();
    }
    for group in 0..groups {
        write!(body, "s{group}: native_frame_{group}_{name}(), ").unwrap();
    }
    body.push_str("};\n");
    let mut part = String::new();
    let mut count = 0;
    let mut flush = |part: &mut String, body: &mut String| {
        if !part.is_empty() {
            writeln!(
                output,
                "fn native_part_{count}_{name}({FRAME}: &mut NativeFrame_{name}) {{\n{part}}}"
            )
            .unwrap();
            writeln!(body, "native_part_{count}_{name}({FRAME});").unwrap();
            part.clear();
            count += 1;
        }
    };
    for (inline, group) in parts {
        let mut text = String::new();
        for statement in group {
            rewrite(&code, statement, &names, &mut text)?;
            text.push('\n');
        }
        if inline {
            flush(&mut part, &mut body);
            body.push_str(&text);
        } else {
            if part.len() + text.len() > PART {
                flush(&mut part, &mut body);
            }
            part.push_str(&text);
        }
    }
    flush(&mut part, &mut body);
    drop(flush);
    output.push_str(&body);
    output.push_str("}\n");
    Ok(output)
}

fn excerpt(text: &str) -> String {
    text.chars().take(160).collect()
}

/// Copies a statement with the frame in place of the locals.
fn rewrite(
    code: &Code<'_>,
    statement: std::ops::Range<usize>,
    names: &HashMap<String, String>,
    output: &mut String,
) -> Result<(), String> {
    let mut copied = code.tokens[statement.start].start;
    let mut depth = 0;
    // Names a nested block binds again, from the end of their `let` to the end
    // of the block, and closures that own what they use.
    let mut pending = Vec::<(&str, i32)>::new();
    let mut hidden = Vec::<(&str, i32)>::new();
    let mut closures = Vec::<i32>::new();
    let mut parameters_end = statement.start;
    for index in statement.clone() {
        let token = code.tokens[index];
        match token.kind {
            K::OpenBrace | K::OpenParen | K::OpenBracket => depth += 1,
            K::CloseBrace | K::CloseParen | K::CloseBracket => {
                depth -= 1;
                hidden.retain(|(_, block)| *block <= depth);
                closures.retain(|closure| *closure <= depth);
            }
            K::Semi | K::Comma if index >= parameters_end => {
                closures.retain(|closure| *closure != depth);
                if token.kind == K::Semi {
                    hidden.extend(pending.iter().filter(|(_, block)| *block == depth));
                    pending.retain(|(_, block)| *block != depth);
                }
            }
            _ => {}
        }
        if token.kind != K::Ident {
            continue;
        }
        let word = code.word(index);
        if word == "move" {
            let mut bars = (index..statement.end).filter(|at| code.kind(*at) == Some(K::Or));
            parameters_end = bars.nth(1).unwrap_or(index);
            closures.push(depth);
            continue;
        }
        let Some(place) = names.get(word) else {
            continue;
        };
        let before = index.checked_sub(1).map_or("", |index| code.word(index));
        if before == "." || hidden.iter().any(|(name, _)| *name == word) {
            continue;
        }
        if before == "let" || (before == "mut" && code.word(index.saturating_sub(2)) == "let") {
            pending.push((word, depth));
            continue;
        }
        let labels = code.word(index + 1) == ":" && code.word(index + 2) != ":";
        if matches!(before, "mut" | "|" | "'") || labels || !closures.is_empty() {
            return Err(format!(
                "{word} is not a plain use: {}",
                excerpt(code.slice(&statement))
            ));
        }
        output.push_str(&code.text[copied..token.start]);
        output.push_str(place);
        copied = token.end;
    }
    output.push_str(&code.text[copied..code.tokens[statement.end - 1].end]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn locals_move_to_a_frame() {
        let source = "\nfn f(c0: Cell, mut p0: Value) -> () {\nlet _source_frame = push();\nlet p0 = native_cell(p0);\nlet mut v1: U3 = U3::V1(());\nlet v2: Cell = native_cell(U3::V1(()));\nv1 = U3::V0(text(\"v1\"));\nlet late: Value = make(v1.clone());\nuse_it(late, p0.clone(), data.v1);\nif v1.is_ok() { return; }\nnative_cell_write(&v2, v1.clone());\n}\n";
        let text = split(source).unwrap();
        assert!(
            text.contains("struct NativeFrame0_f {\nv1: U3,\nv2: Cell,\n}"),
            "{text}"
        );
        assert!(text.contains("struct NativeFrame_f {\nc0: Cell,\np0: runtime::Gc<NativeCell<Value>>,\ns0: NativeFrame0_f,\n}"), "{text}");
        assert!(text.contains("native_frame.s0.v1 = U3::V0(text(\"v1\"));\nlet late: Value = make(native_frame.s0.v1.clone());\nuse_it(late, native_frame.p0.clone(), data.v1);"), "{text}");
        assert!(text.contains("native_part_0_f(native_frame);\nif native_frame.s0.v1.is_ok() { return; }\nnative_part_1_f(native_frame);\n}"), "{text}");
    }

    #[test]
    fn a_block_can_bind_a_name_again() {
        let source = "fn f() -> () {
let v1: Cell = native_cell(U3::V1(()));
g(vec![{ let v1 = v1.clone(); h(move |a, b| v1.set(a, b)) }], v1.get());
}
";
        let text = split(source).unwrap();
        assert!(text.contains("g(vec![{ let v1 = native_frame.s0.v1.clone(); h(move |a, b| v1.set(a, b)) }], native_frame.s0.v1.get());"), "{text}");
    }

    #[test]
    fn an_owning_closure_cannot_use_the_frame() {
        assert!(
            split(
                "fn f() -> () {
let mut v1: U3 = U3::V1(());
g(move || v1.clone());
}
"
            )
            .is_err()
        );
        assert!(
            split(
                "fn f() -> () {
let mut v1: U3 = U3::V1(());
g(|v1| v1.clone());
}
"
            )
            .is_err()
        );
    }
}
