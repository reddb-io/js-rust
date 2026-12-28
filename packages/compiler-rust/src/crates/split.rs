//! Lower the compiler's generated Rust into independently compilable libraries.
//! Only item headers and data layouts need parsing. Lex bodies once for edges,
//! leaving comments, literals, lifetimes and nested blocks intact.
use quote::ToTokens;
use rustc_lexer::{TokenKind as K, tokenize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

const PREAMBLE: &str =
    "#![forbid(unsafe_code)]\n#![allow(warnings)]\n#![recursion_limit=\"512\"]\n";
const API_WIDTH: usize = 48;
// Resolving every fn pointer in the final binary forces rustc to load
// thousands of signatures simultaneously. Bound that work per library.
const TABLES_PER_BRIDGE: usize = 96;

#[derive(Default)]
pub(super) struct Bridge {
    pub source: String,
    pub dependencies: BTreeSet<usize>,
    calls: String,
}
pub(super) struct Plan {
    pub libs: Vec<String>,
    pub dense_units: BTreeSet<usize>,
    pub support_units: usize,
    pub bridges: Vec<Bridge>,
    pub root: String,
    pub imports: usize,
}

struct Body<'a> {
    name: &'a str,
    frames: &'a str,
    source: &'a str,
    signature: &'a str,
    owner: usize,
}

#[derive(Default)]
struct Unit {
    dense: bool,
    src: String,
    imports: BTreeSet<usize>,
}

struct Item<'a> {
    start: usize,
    kind: &'a str,
    head: &'a str,
    attrs: &'a str,
    text: &'a str,
}

fn items<'a>(
    source: &'a str,
    mut accept: impl FnMut(Item<'a>) -> Result<(), String>,
) -> Result<(), String> {
    let mut offset = 0;
    let mut start = None;
    let mut keyword = None;
    let mut braces = 0;
    let mut parens = 0;
    let mut brackets = 0;
    let mut body = None;
    let mut inner = false;
    for token in tokenize(source) {
        let pos = offset;
        offset += token.len;
        let word = &source[pos..offset];
        if matches!(
            token.kind,
            K::Whitespace | K::LineComment | K::BlockComment { .. }
        ) {
            continue;
        }
        let first = *start.get_or_insert(pos);
        match token.kind {
            K::Not if keyword.is_none() && brackets == 0 => inner = true,
            K::Ident if brackets == 0 && keyword.is_none() => keyword = Some((word, pos)),
            K::OpenBracket => brackets += 1,
            K::CloseBracket => {
                brackets -= 1;
                if inner && brackets == 0 {
                    start = None;
                    inner = false;
                    continue;
                }
            }
            K::OpenParen => parens += 1,
            K::CloseParen => parens -= 1,
            K::OpenBrace => {
                if braces == 0 && parens == 0 && brackets == 0 {
                    body = Some(pos);
                }
                braces += 1;
            }
            K::CloseBrace => braces -= 1,
            _ => {}
        }
        if braces != 0 || parens != 0 || brackets != 0 {
            continue;
        }
        let Some((kind, at)) = keyword else { continue };
        if token.kind == K::Semi
            || (token.kind == K::CloseBrace
                && body.is_some()
                && !matches!(kind, "const" | "static" | "use" | "type"))
        {
            accept(Item {
                start: first,
                kind,
                attrs: &source[first..at],
                head: source[at..body.unwrap_or(offset)].trim_end(),
                text: &source[at..offset],
            })?;
            start = None;
            keyword = None;
            body = None;
        }
    }
    if start.is_some() {
        return Err(format!("incomplete Rust item at {start:?}"));
    }
    Ok(())
}

fn expose(item: &Item<'_>, dest: &mut String) -> Result<(), String> {
    dest.push_str(item.attrs);
    match item.kind {
        "struct" => {
            let mut record =
                syn::parse_str::<syn::ItemStruct>(item.text).map_err(|e| e.to_string())?;
            record.vis = syn::parse_quote!(pub);
            for field in &mut record.fields {
                field.vis = syn::parse_quote!(pub);
            }
            dest.push_str(&record.into_token_stream().to_string());
        }
        "impl" if !item.head.split_whitespace().any(|w| w == "for") => {
            let mut methods =
                syn::parse_str::<syn::ItemImpl>(item.text).map_err(|e| e.to_string())?;
            for entry in &mut methods.items {
                if let syn::ImplItem::Fn(method) = entry {
                    method.vis = syn::parse_quote!(pub);
                }
            }
            dest.push_str(&methods.into_token_stream().to_string());
        }
        "impl" => dest.push_str(item.text),
        "thread_local" => {
            let mut prev = 0;
            for token in tokenize(item.text) {
                let next = prev + token.len;
                if token.kind == K::Ident && &item.text[prev..next] == "static" {
                    dest.push_str("pub ");
                }
                dest.push_str(&item.text[prev..next]);
                prev = next;
            }
        }
        "fn" | "type" | "enum" | "const" | "trait" | "use" | "static" => {
            dest.push_str("pub ");
            dest.push_str(item.text);
        }
        other => {
            return Err(format!(
                "unsupported emitted item {other} at {}",
                item.start
            ));
        }
    }
    dest.push('\n');
    Ok(())
}

fn boundary(signature: &str) -> Result<(String, String, String, String), String> {
    let sig = syn::parse_str::<syn::Signature>(signature)
        .map_err(|e| format!("invalid generated signature {signature}: {e}"))?;
    let mut types = Vec::new();
    let mut params = Vec::new();
    let mut args = Vec::new();
    for (idx, input) in sig.inputs.iter().enumerate() {
        let syn::FnArg::Typed(arg) = input else {
            return Err("unexpected receiver".into());
        };
        let ty = arg.ty.to_token_stream().to_string();
        params.push(format!("a{idx}:{ty}"));
        types.push(ty);
        args.push(format!("a{idx}"));
    }
    Ok((
        types.join(","),
        params.join(","),
        args.join(","),
        sig.output.into_token_stream().to_string(),
    ))
}

fn visit_references(source: &str, ids: &HashMap<&str, usize>, mut visit: impl FnMut(usize)) {
    let mut pos = 0;
    for token in tokenize(source) {
        let next = pos + token.len;
        if token.kind == K::Ident
            && let Some(&id) = ids.get(&source[pos..next])
        {
            visit(id);
        }
        pos = next;
    }
}

fn references(unit: &mut Unit, index: usize, ids: &HashMap<&str, usize>, bodies: &[Body<'_>]) {
    visit_references(&unit.src, ids, |id| {
        if bodies[id].owner != index {
            unit.imports.insert(id);
        }
    });
}

// Taking an address in a generated import table retains even a dead recursive
// component at link time. Trace before building those tables. Root all shared
// items (including impls, statics and aliases) and follow identifiers, not
// just calls, so function values and references in suspension frames survive.
fn reachable(main: &str, shared: &str, bodies: &[Body<'_>]) -> Result<Vec<bool>, String> {
    let mut ids = HashMap::new();
    for (id, body) in bodies.iter().enumerate() {
        if ids.insert(body.name, id).is_some() {
            return Err(format!("duplicate function {}", body.name));
        }
    }
    let mut live = vec![false; bodies.len()];
    let mut stack = Vec::new();
    let mut scan = |source: &str, stack: &mut Vec<usize>| {
        visit_references(source, &ids, |id| {
            if !std::mem::replace(&mut live[id], true) {
                stack.push(id);
            }
        });
    };
    scan(main, &mut stack);
    scan(shared, &mut stack);
    while let Some(id) = stack.pop() {
        scan(bodies[id].source, &mut stack);
        scan(bodies[id].frames, &mut stack);
    }
    Ok(live)
}

#[cfg(test)]
pub(super) fn split(source: &str, limit: usize, owners: &[super::Owner]) -> Result<Plan, String> {
    partition(source, limit, owners, false)
}

pub(super) fn partition(
    source: &str,
    limit: usize,
    owners: &[super::Owner],
    compact: bool,
) -> Result<Plan, String> {
    let mut types = Unit::default();
    let mut bodies = Vec::new();
    let mut main = None;
    let mut aliases = BTreeSet::new();
    let mut ranges = owners.iter().peekable();
    // Suspension frames are private implementation details of one function.
    // Keeping them there avoids making a local await edit a global ABI change.
    let mut frames = owners.iter().filter_map(|o| o.frames.as_ref()).peekable();
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    items(source, |item| {
        while frames.peek().is_some_and(|r| r.end <= item.start) {
            frames.next();
        }
        if frames.peek().is_some_and(|r| r.contains(&item.start)) {
            return Ok(());
        }
        if item.kind == "use"
            && let Some(target) = item.text.strip_prefix("use self::")
        {
            aliases.insert(
                target
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        // The shared crate interleaves generic functions, impls, and types.
        // Preserve real item boundaries instead of attributing every match
        // arm between two free functions to one giant dispatch table.
        if compact && item.kind == "impl" {
            types.dense |= super::dense_item(item.text);
        }
        if item.kind != "fn" {
            return expose(&item, &mut types.src);
        }
        let name = item.head[2..]
            .trim_start()
            .split(['(', '<', ' '])
            .next()
            .unwrap_or("");
        if name == "main" {
            main = Some(item.text.to_owned());
            return Ok(());
        }
        if item.head.contains("impl ")
            || item.head[2..].trim_start()[name.len()..]
                .trim_start()
                .starts_with('<')
        {
            types.dense |= compact && super::dense_item(item.text);
            return expose(&item, &mut types.src);
        }
        while ranges.peek().is_some_and(|r| r.body.end <= item.start) {
            ranges.next();
        }
        let owner = ranges.peek().filter(|r| r.body.contains(&item.start));
        let group = owner.map_or(0, |r| r.group + 1);
        groups.entry(group).or_default().push(bodies.len());
        bodies.push(Body {
            name,
            frames: owner
                .and_then(|r| r.frames.as_ref())
                .map_or("", |r| &source[r.clone()]),
            source: &source[item.start..item.start + item.attrs.len() + item.text.len()],
            signature: item.head,
            owner: 0,
        });
        Ok(())
    })?;
    let main = main.ok_or("missing native entry")?;
    let live = if compact {
        reachable(&main, &types.src, &bodies)?
    } else {
        vec![true; bodies.len()]
    };
    if compact && std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|s| s == "1") {
        eprintln!(
            "js-rust: removed {} of {} functions before linking",
            live.iter().filter(|&&b| !b).count(),
            live.len()
        );
    }
    let mut units = vec![types];
    let mut ids = HashMap::new();
    // Group zero holds generated support functions shared across modules.
    let mut support_units = 1;
    for (group, members) in &groups {
        // Shared conversion helpers instantiate many generic bodies, so their
        // LLVM input grows far faster than their source. Compact builds give
        // them half the budget to keep each rustc process within memory.
        let budget = if compact && *group == 0 {
            limit / 2
        } else {
            limit
        };
        let mut current: Option<usize> = None;
        for &id in members {
            if !live[id] {
                continue;
            }
            let body = &mut bodies[id];
            if aliases.contains(body.name) {
                units[0].dense |= compact && super::dense_item(body.source);
                let at = body
                    .source
                    .find(body.signature)
                    .ok_or("missing alias header")?;
                writeln!(
                    units[0].src,
                    "{}pub {}",
                    &body.source[..at],
                    &body.source[at..]
                )
                .unwrap();
                continue;
            }
            // Isolate oversized initializers. Other functions in the same
            // source group should keep optimization and their own cache key.
            let dense = compact && super::dense_item(body.source);
            let index = match current {
                Some(i)
                    if !dense
                        && units[i].src.len() + body.frames.len() + body.source.len() <= budget =>
                {
                    i
                }
                _ => {
                    units.push(Unit::default());
                    current = (!dense).then_some(units.len() - 1);
                    units.len() - 1
                }
            };
            units[index].dense = dense;
            body.owner = index;
            if ids.insert(body.name, id).is_some() {
                return Err(format!("duplicate function {}", body.name));
            }
            let rest = body.source;
            units[index].src.push_str(body.frames);
            let at = rest.find(body.signature).ok_or("missing function header")?;
            writeln!(units[index].src, "{}pub {}", &rest[..at], &rest[at..]).unwrap();
        }
        if *group == 0 {
            support_units = units.len();
        }
    }
    let mut root = format!("{PREAMBLE}use js_part_0::*;\n");
    let mut entry = Unit {
        src: main,
        ..Unit::default()
    };
    references(&mut entry, usize::MAX, &ids, &bodies);
    for &id in &entry.imports {
        let f = &bodies[id];
        writeln!(root, "use js_part_{}::{};", f.owner, f.name).unwrap();
    }
    let mut bridges = Vec::<Bridge>::new();
    let mut tables = 0;
    let mut imports = 0;
    let mut boundaries = HashMap::new();
    let mut libs = Vec::new();
    for (i, unit) in units.iter_mut().enumerate() {
        references(unit, i, &ids, &bodies);
        imports += unit.imports.len();
        let mut lib = String::from(PREAMBLE);
        if i != 0 {
            lib.push_str("use js_part_0::*;\n");
        }
        lib.push_str(&unit.src);
        let calls: Vec<_> = unit.imports.iter().copied().collect();
        for (n, chunk) in calls.chunks(API_WIDTH).enumerate() {
            if tables % TABLES_PER_BRIDGE == 0 {
                bridges.push(Bridge::default());
            }
            tables += 1;
            let bridge = bridges.last_mut().unwrap();
            bridge.dependencies.insert(i);
            let api = format!("JsLinks_{i}_{n}");
            let table = format!("JS_LINKS_{i}_{n}");
            let install = format!("js_connect_{i}_{n}");
            writeln!(lib, "pub struct {api} {{").unwrap();
            writeln!(
                bridge.source,
                "fn {install}() {{ js_part_{i}::{table}.set(js_part_{i}::{api} {{"
            )
            .unwrap();
            let mut wrappers = String::new();
            for &id in chunk {
                let f = &bodies[id];
                let name = f.name;
                let (types, params, args, result) = match boundaries.entry(id) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(boundary(f.signature)?)
                    }
                };
                writeln!(lib, "pub {name}:fn({types}){result},").unwrap();
                bridge.dependencies.insert(f.owner);
                writeln!(bridge.source, "{name}:js_part_{}::{name},", f.owner).unwrap();
                writeln!(wrappers,"fn {name}({params}){result} {{ ({table}.get().expect(\"native imports initialized\").{name})({args}) }}").unwrap();
            }
            writeln!(lib,"}}\npub static {table}:std::sync::OnceLock<{api}>=std::sync::OnceLock::new();\n{wrappers}").unwrap();
            bridge
                .source
                .push_str("}).unwrap_or_else(|_|panic!(\"duplicate native imports\")); }\n");
            writeln!(bridge.calls, "{install}();").unwrap();
        }
        libs.push(lib);
    }
    let mut connect = String::new();
    if bridges.len() == 1 {
        let bridge = bridges.pop().unwrap();
        root.push_str(&bridge.source);
        connect = bridge.calls;
    } else {
        for (index, bridge) in bridges.iter_mut().enumerate() {
            bridge.source.insert_str(0, PREAMBLE);
            writeln!(bridge.source, "pub fn install() {{\n{}}}", bridge.calls).unwrap();
            writeln!(connect, "js_bridge_{index}::install();").unwrap();
        }
    }
    root.push_str(&entry.src.replacen('{', &format!("{{\n{connect}"), 1));
    Ok(Plan {
        libs,
        support_units,
        dense_units: units
            .iter()
            .enumerate()
            .filter_map(|(index, unit)| unit.dense.then_some(index))
            .collect(),
        bridges,
        root,
        imports,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_initializer_does_not_disable_optimization_for_neighbors() {
        let writes = "literal_entries.push((key, value));".repeat(12_000);
        let input = format!(
            "fn before() {{}} fn load() {{ {writes} }} fn after() {{}} fn main() {{ before(); load(); after(); }}"
        );
        let plan = partition(&input, 2_300_000, &[], true).unwrap();
        assert_eq!(plan.dense_units, BTreeSet::from([2]));
        assert!(plan.libs[1].contains("pub fn before("));
        assert!(plan.libs[2].contains("pub fn load("));
        assert!(plan.libs[3].contains("pub fn after("));
    }

    #[test]
    fn compact_support_functions_use_half_the_library_budget() {
        let src = "fn a() { work(); } fn b() { work(); } fn m() { work(); } fn n() { work(); } fn main() { a(); b(); m(); n(); }";
        let owners = [super::super::Owner {
            body: src.find("fn m()").unwrap()..src.find("fn main()").unwrap(),
            frames: None,
            group: 0,
        }];
        let plan = partition(src, 50, &owners, true).unwrap();
        assert_eq!(plan.support_units, 3);
        assert_eq!(plan.libs.len(), 4);
        assert!(plan.libs[3].contains("pub fn m(") && plan.libs[3].contains("pub fn n("));
    }

    #[test]
    fn compact_keeps_function_values_and_removes_unreachable_cycles() {
        let src = r#"
            static INIT: fn() = start;
            fn start() { invoke(callback); }
            fn invoke(f: fn()) { f(); }
            fn callback() {}
            fn dead1() { dead2(); }
            fn dead2() { dead1(); }
            fn main() { let _ = "dead1"; INIT(); }
        "#;
        let plan = partition(src, 1, &[], true).unwrap();
        let all = plan.libs.join("\n");
        assert!(all.contains("pub fn callback"));
        assert!(all.contains("pub fn invoke"));
        assert!(!all.contains("dead1"));
        assert!(!all.contains("dead2"));
        assert_eq!(plan.libs.len(), 4);
    }

    #[test]
    fn nested_tokens_and_cycles_use_typed_links() {
        let src = r##"#![forbid(unsafe_code)]
            #[derive(Clone)] struct State { age: u32 }
            fn left(s: &State) -> u32 { let _ = r#" } fn hidden() {"#; right(s) }
            fn right(s: &State) -> u32 { /* } */ if s.age > 1 { left(s) } else { s.age } }
            fn main() { left(&State{age:1}); }
        "##;
        let plan = split(src, 1, &[]).unwrap();
        assert_eq!(plan.libs.len(), 3);
        assert_eq!(plan.imports, 2);
        assert!(plan.libs[0].contains("pub age"));
        assert!(plan.libs[1].contains("pub right:fn("));
        assert!(plan.libs[2].contains("pub left:fn("));
        assert!(!plan.root.contains("hidden"));
        assert!(
            plan.root.find("js_connect_1_0();").unwrap() < plan.root.find("left(&State").unwrap()
        );
    }

    #[test]
    fn large_link_tables_are_installed_in_bounded_libraries() {
        // A single importer needs one table beyond the first bridge.
        let size = TABLES_PER_BRIDGE * API_WIDTH + 1;
        let mut src = String::new();
        for i in 0..size {
            writeln!(src, "fn target_{i}() {{}}").unwrap();
        }
        let start = src.len();
        src.push_str("fn caller() {");
        for i in 0..size {
            writeln!(src, "target_{i}();").unwrap();
        }
        src.push_str("}\n");
        let owner = super::super::Owner {
            body: start..src.len(),
            frames: None,
            group: 0,
        };
        src.push_str("fn main() { caller(); }");
        let plan = split(&src, usize::MAX, &[owner]).unwrap();
        assert_eq!(plan.support_units, 2);
        assert_eq!(plan.imports, size);
        assert_eq!(plan.bridges.len(), 2);
        assert_eq!(plan.root.matches("::install();").count(), 2);
        assert!(!plan.root.contains("JS_LINKS"));
        for (i, bridge) in plan.bridges.iter().enumerate() {
            assert_eq!(bridge.dependencies, BTreeSet::from([1, 2]));
            let count = if i == 0 { TABLES_PER_BRIDGE } else { 1 };
            assert_eq!(bridge.source.matches(".set(").count(), count);
        }
    }

    #[test]
    fn suspension_frame_belongs_to_its_function_only() {
        let frame = "struct PrivateFrame { n: u32 }\n";
        let body = "fn resume() -> u32 { PrivateFrame { n: 1 }.n }\n";
        let src = format!("{frame}{body}fn next() -> u32 {{ resume() }} fn main() {{ next(); }}");
        let owner = super::super::Owner {
            body: frame.len()..frame.len() + body.len(),
            frames: Some(0..frame.len()),
            group: 1,
        };
        let plan = split(&src, 1, &[owner]).unwrap();
        assert!(!plan.libs[0].contains("PrivateFrame"));
        assert_eq!(
            plan.libs
                .iter()
                .filter(|s| s.contains("PrivateFrame"))
                .count(),
            1
        );
        assert!(
            plan.libs
                .iter()
                .any(|s| s.contains(frame) && s.contains(body))
        );
    }

    #[test]
    fn body_edits_leave_unaffected_library_sources_identical() {
        let source =
            "fn plus(x:u32)->u32{x+1} fn twice(x:u32)->u32{plus(x)*2} fn main(){twice(1);}";
        let first = split(source, 1, &[]).unwrap();
        let second = split(&source.replace("x+1", "x+2"), 1, &[]).unwrap();
        assert_eq!(first.root, second.root);
        assert_eq!(first.libs[0], second.libs[0]);
        assert_ne!(first.libs[1], second.libs[1]);
        assert_eq!(first.libs[2], second.libs[2]);
        let changed = split(&source.replace("plus(x:u32)", "plus(x:u16)"), 1, &[]).unwrap();
        assert_ne!(first.libs[2], changed.libs[2]);
    }
}
