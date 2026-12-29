//! What a program knows about its functions at run time: name, length and
//! source text. A nested function's text is part of the text of the function
//! around it, so each outermost text is stored once and every function keeps
//! only its range.
use std::collections::BTreeMap;
use std::fmt::Write;

use super::Emission;

/// Where the source text of one function is: a file and the first byte in it.
/// Text the program does not contain, such as that of a built-in, has no place.
fn locate(module: &Emission<'_>, loc: &crate::ir::Loc, source: &str) -> Option<usize> {
    let start = usize::try_from(loc.start).ok()?;
    let end = usize::try_from(loc.end).ok()?;
    let file = module.source_text(&loc.file)?;
    Some(start + file.text.get(start..end)?.find(source)?)
}

/// Where a class begins in its declaration: after comments and `export`.
/// TypeScript declares more than Node keeps.
fn class_start(file: &str, declaration: &str) -> Option<usize> {
    if !(file.ends_with(".js") || file.ends_with(".cjs") || file.ends_with(".mjs")) {
        return None;
    }
    let mut rest = declaration;
    loop {
        rest = rest.trim_start();
        if let Some(comment) = rest.strip_prefix("//") {
            rest = &comment[comment.find('\n')?..];
        } else if let Some(comment) = rest.strip_prefix("/*") {
            rest = &comment[comment.find("*/")? + 2..];
        } else if let Some(modified) = rest
            .strip_prefix("export")
            .or_else(|| rest.strip_prefix("default"))
        {
            rest = modified;
        } else {
            return rest
                .starts_with("class")
                .then_some(declaration.len() - rest.len());
        }
    }
}

pub(super) fn definitions(module: &Emission<'_>, output: &mut String) {
    let mut names = String::new();
    let mut strings = String::new();
    // Per file: (start, end, function).
    let mut placed: BTreeMap<&str, Vec<(usize, usize, usize)>> = BTreeMap::new();
    let mut text = String::new();
    let mut ranges = BTreeMap::new();
    let mut loose: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (index, function) in module.functions.iter().enumerate() {
        if function.name.starts_with("native_standard_string_") {
            write!(strings, " | {index}").unwrap();
            write!(names, "({index}, \"String\", 1, true), ").unwrap();
            continue;
        }
        let Some(metadata) = module.function_names.get(&function.name) else {
            continue;
        };
        write!(
            names,
            "({index}, {:?}, {}, {}), ",
            metadata.name, metadata.length, metadata.ordinary_prototype
        )
        .unwrap();
        let source = metadata.source.as_str();
        if source.is_empty() {
            continue;
        }
        if let Some(start) = locate(module, &function.loc, source) {
            placed.entry(&function.loc.file).or_default().push((
                start,
                start + source.len(),
                index,
            ));
        } else {
            let range = *loose.entry(source).or_insert_with(|| {
                let start = text.len();
                text.push_str(source);
                (start, text.len())
            });
            ranges.insert(index, range);
        }
    }
    // Classes follow the functions.
    for (index, class) in module.classes.iter().enumerate() {
        let (Ok(start), Ok(end)) = (
            usize::try_from(class.loc.start),
            usize::try_from(class.loc.end),
        ) else {
            continue;
        };
        let begin = (!class.runtime && start < end)
            .then(|| module.source_text(&class.loc.file))
            .flatten()
            .and_then(|file| class_start(&class.loc.file, file.text.get(start..end)?));
        if let Some(begin) = begin {
            placed.entry(&class.loc.file).or_default().push((
                start + begin,
                end,
                module.functions.len() + index,
            ));
        }
    }
    for (file, mut functions) in placed {
        // An enclosing function comes before the functions inside it.
        functions.sort_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
        let source = module.source_text(file).expect("a placed function");
        let mut copied = 0..0;
        let mut offset = 0;
        for (start, end, index) in functions {
            if start >= copied.end {
                offset = text.len();
                copied = start..start;
            }
            if end > copied.end {
                text.push_str(&source.text[copied.end..end]);
                copied.end = end;
            }
            ranges.insert(
                index,
                (offset + start - copied.start, offset + end - copied.start),
            );
        }
    }
    let ranges = ranges
        .iter()
        .map(|(index, (start, end))| format!("({index}, {start}, {end})"))
        .collect::<Vec<_>>()
        .join(", ");
    let source_start = output.len();
    writeln!(output, "fn native_function_source(index: usize) -> Option<&'static str> {{ static TEXT: &str = {text:?}; static RANGES: &[(u32, u32, u32)] = &[{ranges}]; let at = RANGES.binary_search_by_key(&index, |entry| entry.0 as usize).ok()?; let (_, start, end) = RANGES[at]; Some(&TEXT[start as usize..end as usize]) }}").unwrap();
    module
        .function_source_range
        .set(source_start..output.len())
        .expect("one function source table per emission");
    let class = if module.classes.is_empty() {
        "None".into()
    } else {
        format!(
            "native_function_source({} + native_class_layout(native_value_class(value)?))",
            module.functions.len()
        )
    };
    let is_class = if module.classes.is_empty() {
        "{ let _ = value; false }"
    } else {
        "native_value_class(value).is_some()"
    };
    writeln!(
        output,
        "fn native_value_is_class(value: &NativeValue) -> bool {{ {is_class} }}"
    )
    .unwrap();
    writeln!(
        output,
        "fn native_class_source(value: &NativeValue) -> Option<&'static str> {{ {class} }}"
    )
    .unwrap();
    writeln!(output, "fn native_standard_string_function(index: usize) -> bool {{ matches!(index, usize::MAX{strings}) }}").unwrap();
    writeln!(output, "fn native_function_metadata(index: usize) -> Option<(&'static str, usize, bool)> {{ static NAMES: &[(u32, &str, u32, bool)] = &[{names}]; let at = NAMES.binary_search_by_key(&index, |entry| entry.0 as usize).ok()?; let (_, name, length, ordinary) = NAMES[at]; Some((name, length as usize, ordinary)) }}").unwrap();
}
