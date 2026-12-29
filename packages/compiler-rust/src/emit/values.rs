//! Native value erasure keeps typed owning handles and compiled call targets.
use super::*;
use std::fmt::Write;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct AdapterPruning {
    pub discovered: usize,
    pub retained: usize,
    pub removed_bytes: usize,
}

fn adapter_name_at(value: &str, start: usize) -> Option<&str> {
    const PREFIXES: [&str; 3] = ["native_box_", "native_try_", "native_check_"];
    let tail = &value[start..];
    let prefix = PREFIXES
        .into_iter()
        .find(|prefix| tail.starts_with(prefix))?;
    let digits = tail[prefix.len()..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    (digits != 0).then(|| &tail[..prefix.len() + digits])
}

fn adapter_names(value: &str) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    for prefix in ["native_box_", "native_try_", "native_check_"] {
        let mut offset = 0;
        while let Some(relative) = value[offset..].find(prefix) {
            let start = offset + relative;
            if let Some(name) = adapter_name_at(value, start) {
                names.insert(name.to_owned());
                offset = start + name.len();
            } else {
                offset = start + prefix.len();
            }
        }
    }
    names
}

fn adapter_definition_name(line: &str) -> Option<String> {
    let start = line.find("fn native_")? + 3;
    let name = adapter_name_at(line, start)?;
    line[start + name.len()..]
        .starts_with('(')
        .then(|| name.to_owned())
}

/// Remove generated value adapters that cannot be reached by the emitted
/// program. Dependencies between adapters are followed transitively, so an
/// array or union view retains every box/check/try operation needed by its
/// conversion body. This is deliberately limited to the mechanically emitted
/// one-line adapter family; general Rust source remains untouched.
pub(super) fn prune_unused_adapters(source: String) -> (String, AdapterPruning) {
    let lines = source.split_inclusive('\n').collect::<Vec<_>>();
    let mut definitions = std::collections::BTreeMap::<String, (usize, Vec<String>)>::new();
    for (line_index, line) in lines.iter().enumerate() {
        let Some(name) = adapter_definition_name(line) else {
            continue;
        };
        let dependencies = adapter_names(line)
            .into_iter()
            .filter(|dependency| dependency != &name)
            .collect();
        definitions.insert(name, (line_index, dependencies));
    }
    if definitions.is_empty() {
        return (source, AdapterPruning::default());
    }

    let definition_lines = definitions
        .values()
        .map(|(line, _)| *line)
        .collect::<std::collections::HashSet<_>>();
    let mut reachable = std::collections::BTreeSet::new();
    for (line_index, line) in lines.iter().enumerate() {
        if definition_lines.contains(&line_index) {
            continue;
        }
        reachable.extend(
            adapter_names(line)
                .into_iter()
                .filter(|name| definitions.contains_key(name)),
        );
    }
    let mut pending = reachable.iter().cloned().collect::<Vec<_>>();
    while let Some(name) = pending.pop() {
        let Some((_, dependencies)) = definitions.get(&name) else {
            continue;
        };
        for dependency in dependencies {
            if definitions.contains_key(dependency) && reachable.insert(dependency.clone()) {
                pending.push(dependency.clone());
            }
        }
    }

    let retained_lines = reachable
        .iter()
        .filter_map(|name| definitions.get(name).map(|(line, _)| *line))
        .collect::<std::collections::HashSet<_>>();
    let mut result = String::with_capacity(source.len());
    let mut removed_bytes = 0;
    for (line_index, line) in lines.into_iter().enumerate() {
        if definition_lines.contains(&line_index) && !retained_lines.contains(&line_index) {
            removed_bytes += line.len();
        } else {
            result.push_str(line);
        }
    }
    (
        result,
        AdapterPruning {
            discovered: definitions.len(),
            retained: retained_lines.len(),
            removed_bytes,
        },
    )
}

/// Whether the program reads the process object as a value, directly or as a
/// property of the global object.
pub(super) fn uses_process_value(module: &Module) -> bool {
    let mut process = false;
    let mut global = false;
    let mut named = false;
    module.visit_expressions(&mut |value| match value {
        Expr::Intrinsic { name, .. } => {
            process |= name == "global.process";
            global |= name == "global.object";
        }
        Expr::StrLit { value, .. } => named |= value == "process",
        _ => {}
    });
    process || (global && named)
}

/// Whether the program reads its CommonJS modules as values.
pub(super) fn uses_module_values(module: &Module) -> bool {
    let mut used = false;
    module.visit_expressions(&mut |value| {
        used |= matches!(value, Expr::Intrinsic { name, .. } if name == "module.link");
    });
    used
}

/// Typed array constructors as values, with their element types.
const TYPED_ARRAY_CONSTRUCTORS: [(&str, &str); 7] = [
    ("global.float32ArrayConstructor", "f32"),
    ("global.float64ArrayConstructor", "f64"),
    ("global.int8ArrayConstructor", "i8"),
    ("global.int16ArrayConstructor", "i16"),
    ("global.int32ArrayConstructor", "i32"),
    ("global.uint16ArrayConstructor", "u16"),
    ("global.uint32ArrayConstructor", "u32"),
];

pub(super) fn collect_types(
    module: &Module,
    callable_functions: &std::collections::HashSet<String>,
) -> Vec<Type> {
    fn visit(ty: &Type, out: &mut Vec<Type>, seen: &mut std::collections::HashSet<Type>) {
        if *ty == Type::Void || !seen.insert(ty.clone()) {
            return;
        }
        out.push(ty.clone());
        match ty {
            Type::Func { params, ret, .. } => {
                for p in params {
                    visit(p, out, seen);
                }
                visit(ret, out, seen);
            }
            Type::Array { elem } | Type::Set { elem } => visit(elem, out, seen),
            Type::Promise { inner } => visit(inner, out, seen),
            Type::Generator {
                yield_type,
                return_type,
                next_type,
                ..
            } => {
                visit(yield_type, out, seen);
                visit(return_type, out, seen);
                visit(next_type, out, seen);
            }
            Type::Map { key, value } => {
                visit(key, out, seen);
                visit(value, out, seen);
            }
            _ => {}
        }
    }
    let mut out = vec![
        Type::Dyn,
        Type::Undefined,
        Type::Null,
        Type::F64,
        Type::Bool,
        Type::String,
        Type::Regex,
        Type::Symbol,
        Type::Bigint,
        // Erased paths create Buffers (the `Buffer` global as a value, stream
        // chunks, child process output) even when no static type names one.
        Type::bytes(),
        Type::Map {
            key: Box::new(Type::Dyn),
            value: Box::new(Type::Dyn),
        },
    ];
    // An erased builtin result or callback can expose a native handle even
    // when none of the program's static types mention it.
    module.visit_expressions(&mut |expr| {
        let Expr::LibCall { r#fn, args, .. } = expr else {
            return;
        };
        let handle = match r#fn.as_str() {
            "fs.callbackStat"
            | "fs.callbackLstat"
            | "fs.statSyncNoEntry"
            | "fs.lstatSyncNoEntry"
            | "fs.namespace.lstatSync" => Type::Stats,
            "dyn.cachedNamespace" | "dyn.moduleConstant" => match args.first() {
                Some(Expr::StrLit { value, .. }) => match value.as_str() {
                    "fs" | "fs/promises" => Type::Stats,
                    "crypto" => Type::CryptoHash,
                    "child_process" => Type::Child,
                    _ => return,
                },
                _ => return,
            },
            _ => return,
        };
        if !out.contains(&handle) {
            out.push(handle);
        }
    });
    // `process.argv` read from the process object is the typed array.
    if uses_process_value(module) {
        out.push(Type::Array {
            elem: Box::new(Type::String),
        });
    }
    let mut seen = out
        .iter()
        .cloned()
        .collect::<std::collections::HashSet<_>>();
    for f in &module.functions {
        if callable_functions.contains(&f.name) {
            visit(
                &Type::Func {
                    rest: f.rest,
                    params: f.params.iter().map(|p| p.r#type.clone()).collect(),
                    ret: Box::new(f.call_result()),
                },
                &mut out,
                &mut seen,
            );
        }
        visit(&f.return_type, &mut out, &mut seen);
        // Generator functions publish their owning generator object through
        // call_result even though the function body's return channel may be
        // void. Erased class-method adapters still need that value ABI.
        visit(&f.call_result(), &mut out, &mut seen);
        for l in &f.locals {
            visit(&l.r#type, &mut out, &mut seen);
        }
        for p in &f.params {
            visit(&p.r#type, &mut out, &mut seen);
        }
    }
    for r in &module.records {
        visit(&Type::Record { shape_id: r.id }, &mut out, &mut seen);
        for f in &r.fields {
            visit(&f.r#type, &mut out, &mut seen);
        }
        if let Some(t) = &r.index_value {
            visit(t, &mut out, &mut seen);
        }
    }
    for u in &module.unions {
        visit(&Type::Union { union_id: u.id }, &mut out, &mut seen);
        for t in &u.arms {
            visit(t, &mut out, &mut seen);
        }
    }
    for g in &module.globals {
        visit(&g.r#type, &mut out, &mut seen);
    }
    for c in &module.classes {
        visit(
            &Type::Object {
                class_name: c.name.clone(),
            },
            &mut out,
            &mut seen,
        );
        visit(
            &Type::Classval {
                class_name: c.name.clone(),
            },
            &mut out,
            &mut seen,
        );
        for f in c.fields.iter().skip(module.class_header_len(c)) {
            visit(&f.r#type, &mut out, &mut seen);
        }
    }
    let mut dynamic_u8 = false;
    let mut global_object = false;
    module.visit_expressions(&mut |e| {
        // `new view(...)` on a constructor value creates its typed array.
        if let Expr::Intrinsic { name, .. } = e
            && let Some((_, elem)) = TYPED_ARRAY_CONSTRUCTORS
                .iter()
                .find(|(constructor, _)| constructor == name)
        {
            visit(
                &Type::Bytes {
                    elem: (*elem).into(),
                },
                &mut out,
                &mut seen,
            );
        }
        global_object |= matches!(e, Expr::Intrinsic { name, .. } if name == "global.object");
        dynamic_u8 |=
            matches!(e, Expr::Intrinsic { name, .. } if name == "global.uint8ArrayConstructor");
        visit(&e.ty(), &mut out, &mut seen);
    });
    // The global object hands out constructors as values too.
    if global_object {
        dynamic_u8 = true;
        for class in module
            .classes
            .iter()
            .filter(|class| classes::global_error_class(class))
        {
            visit(
                &Type::Classval {
                    class_name: class.name.clone(),
                },
                &mut out,
                &mut seen,
            );
        }
    }
    // An indirect constructor call returns Dyn. Its result still needs a
    // typed array tag even when the program has no other byte expressions.
    if dynamic_u8 {
        visit(&Type::bytes(), &mut out, &mut seen);
    }
    out
}
pub(super) fn types(module: &Emission<'_>) -> Vec<Type> {
    module.value_types().to_vec()
}
fn id(ty: &Type, module: &Emission<'_>) -> usize {
    module.value_type_id(ty)
}
pub(super) fn specialized(ty: &Type, module: &Emission<'_>) -> bool {
    if let Type::Record { shape_id } = ty
        && record_storage::shared(&module.records[*shape_id], module)
    {
        return false;
    }
    if matches!(ty, Type::Map { key, value } if **key == Type::Dyn && **value == Type::Dyn) {
        return false;
    }
    if matches!(ty, Type::Array { elem } if **elem == Type::Dyn) {
        return false;
    }
    matches!(
        ty,
        Type::Record { .. }
            | Type::Array { .. }
            | Type::Map { .. }
            | Type::Set { .. }
            | Type::Generator { .. }
            | Type::Classval { .. }
            | Type::Bytes { .. }
            | Type::CryptoHash
            | Type::CryptoSign
            | Type::Child
            | Type::Stats
            | Type::Dirent
    )
}
pub(super) fn boxed(ty: &Type, value: &str, module: &Emission<'_>) -> String {
    // Plain scalar variants need no adapter call or unwind edge. Dynamic
    // and caught values already have the representation required here.
    let variant = match ty {
        Type::Dyn | Type::Caught => return value.to_owned(),
        Type::F64 => Some("Number"),
        Type::String => Some("String"),
        Type::Bool => Some("Boolean"),
        _ => None,
    };
    if let Some(variant) = variant {
        return format!("NativeValue::{variant}({value})");
    }
    // A generator's void yield channel has unit storage. Preserve the
    // expression's side effects and expose the JS iterator value undefined.
    if *ty == Type::Void {
        return format!("{{ let _ = {value}; NativeValue::Undefined }}");
    }
    if let Type::Record { shape_id } = ty
        && record_storage::shared(&module.records[*shape_id], module)
    {
        return format!(
            "native_box_shared_record({value}, {})",
            module.record_tag(*shape_id)
        );
    }
    format!("native_box_{}({value})", id(ty, module))
}
fn checked(ty: &Type, value: &str, module: &Emission<'_>) -> String {
    if *ty == Type::Void {
        return format!("{{ let _ = {value}; () }}");
    }
    if let Type::Record { shape_id } = ty
        && record_storage::shared(&module.records[*shape_id], module)
    {
        // A JS dictionary can be the destination of a property copy onto
        // a function. Preserve its call identity and use its actual store.
        // Closed shapes still require a previously established typed view.
        let record = &module.records[*shape_id];
        if record.fields.is_empty() && record.index_value == Some(Type::Dyn) {
            return format!(
                "native_check_dictionary(&({value}), {})",
                module.record_tag(*shape_id)
            );
        }
        return format!(
            "native_check_shared_record(&({value}), {})",
            module.record_tag(*shape_id)
        );
    }
    format!("native_check_{}(&({value}))", id(ty, module))
}

// Only use this when the expression produces an owned value. A typed
// conversion may still need validation and the ordinary adapter path.
pub(super) fn checked_owned(ty: &Type, value: &str, module: &Emission<'_>) -> String {
    if matches!(ty, Type::Dyn | Type::Caught) {
        value.to_owned()
    } else {
        checked(ty, value, module)
    }
}

/// The kinds of value a type admits, as `native_value_kind` reports them.
fn value_kinds(ty: &Type, module: &Emission<'_>) -> u16 {
    match ty {
        Type::String => 1,
        Type::F64 => 2,
        Type::Bool => 4,
        Type::Null => 8,
        Type::Undefined | Type::Void => 16,
        Type::Array { .. } => 32,
        Type::Func { .. } => 64,
        Type::Record { shape_id } if module.records[*shape_id].tuple => 32,
        Type::Record { .. } | Type::Object { .. } | Type::Map { .. } | Type::Set { .. } => 128,
        Type::Union { union_id } => module.unions[*union_id]
            .arms
            .iter()
            .fold(0, |kinds, arm| kinds | value_kinds(arm, module)),
        _ => u16::MAX,
    }
}

/// Reads an async generator through the channel types of another declaration.
/// JavaScript generator functions yield untyped values, while the checker can
/// describe the same generator with its yielded types.
fn async_generator_view_check(
    index: usize,
    ty: &Type,
    types: &[Type],
    module: &Emission<'_>,
) -> Option<String> {
    let Type::Generator {
        r#async: true,
        yield_type,
        return_type,
        next_type,
    } = ty
    else {
        return None;
    };
    let convert = |from: &Type, to: &Type| {
        let boxed = if matches!(from, Type::Void | Type::Undefined) {
            "{ let _ = sc_value; NativeValue::Undefined }".into()
        } else {
            boxed(from, "sc_value", module)
        };
        let converted = if matches!(to, Type::Void | Type::Undefined) {
            format!("{{ let _ = {boxed}; }}")
        } else {
            checked(to, &boxed, module)
        };
        format!(
            "|sc_value: {}| {converted}",
            rust_type(from.clone(), module)
        )
    };
    let mut check = format!("if let Some(exact) = native_try_{index}(value) {{ return exact; }}");
    for (source_index, source) in types.iter().enumerate() {
        let Type::Generator {
            r#async: true,
            yield_type: source_yield,
            return_type: source_return,
            next_type: source_next,
        } = source
        else {
            continue;
        };
        if source_index != index {
            write!(
                check,
                " if let NativeValue::V{source_index}(source) = value {{ return runtime::async_generator_view(source, {}, {}, {}, {}); }}",
                convert(next_type, source_next),
                convert(return_type, source_return),
                convert(source_yield, yield_type),
                convert(source_return, return_type),
            )
            .unwrap();
        }
    }
    Some(check)
}

fn dynamic_generator_adapter(
    index: usize,
    ty: &Type,
    module: &Emission<'_>,
) -> Option<(String, String)> {
    let Type::Generator {
        r#async: false,
        yield_type,
        return_type,
        next_type,
    } = ty
    else {
        return None;
    };
    let runtime_type = rust_type(ty.clone(), module);
    let yield_runtime = rust_type((**yield_type).clone(), module);
    let return_runtime = rust_type((**return_type).clone(), module);
    let next_runtime = rust_type((**next_type).clone(), module);
    let next_argument = if matches!(**next_type, Type::Void | Type::Undefined) {
        "{ let _ = sc_input; NativeValue::Undefined }".into()
    } else {
        boxed(next_type, "sc_input", module)
    };
    let yielded = if matches!(**yield_type, Type::Void | Type::Undefined) {
        "{ let _ = sc_value; () }".into()
    } else {
        checked(yield_type, "sc_value", module)
    };
    let returned = if matches!(**return_type, Type::Void | Type::Undefined) {
        "{ let _ = sc_value; runtime::GeneratorStep::Returned(None) }".into()
    } else {
        format!(
            "runtime::GeneratorStep::Returned(Some({}))",
            checked(return_type, "sc_value", module)
        )
    };
    let return_arguments = if matches!(**return_type, Type::Void | Type::Undefined) {
        "if sc_value.is_some() { vec![NativeValue::Undefined] } else { Vec::new() }".into()
    } else {
        format!(
            "sc_value.clone().map(|sc_value| vec![{}]).unwrap_or_default()",
            boxed(return_type, "sc_value", module)
        )
    };
    let fallback_return = "runtime::GeneratorStep::Returned(sc_value)";
    let definitions = format!(
        "fn native_dynamic_iterator_step_{index}(sc_generator: {runtime_type}, sc_iterator: NativeValue, sc_next: NativeValue, sc_command: runtime::GeneratorCommand<{next_runtime}, {return_runtime}>) -> runtime::GeneratorStep<{yield_runtime}, {return_runtime}> {{ match sc_command {{\n\
runtime::GeneratorCommand::Next(sc_input) => {{ let sc_argument = {next_argument}; let sc_arguments = if runtime::generator_next_has_argument(&sc_generator) {{ vec![sc_argument] }} else {{ Vec::new() }}; let sc_result = native_value_call_with_this(sc_next.clone(), sc_iterator.clone(), sc_arguments, \"Iterator.next\"); if !native_value_test(&sc_result, \"objectInstance\") {{ runtime::throw_type_error(\"Iterator result is not an object\".into()); }} let sc_done = native_value_test(&native_value_get(sc_result.clone(), runtime::string(\"done\")), \"truthy\"); let sc_value = native_value_get(sc_result, runtime::string(\"value\")); if sc_done {{ return {returned}; }} let sc_next_iterator = sc_iterator.clone(); let sc_next_method = sc_next.clone(); runtime::generator_suspend(&sc_generator, move |sc_generator, sc_command| native_dynamic_iterator_step_{index}(sc_generator, sc_next_iterator, sc_next_method, sc_command)); runtime::GeneratorStep::Yielded({yielded}) }},\n\
runtime::GeneratorCommand::Return(sc_value) => {{ if native_value_has_key(sc_iterator.clone(), runtime::string(\"return\")) {{ let sc_arguments = {return_arguments}; let sc_method = native_value_get(sc_iterator.clone(), runtime::string(\"return\")); let sc_result = native_value_call_with_this(sc_method, sc_iterator, sc_arguments, \"Iterator.return\"); if !native_value_test(&sc_result, \"objectInstance\") {{ runtime::throw_type_error(\"Iterator result is not an object\".into()); }} let sc_value = native_value_get(sc_result, runtime::string(\"value\")); {returned} }} else {{ {fallback_return} }} }},\n\
runtime::GeneratorCommand::Throw(sc_reason) => {{ if native_value_has_key(sc_iterator.clone(), runtime::string(\"throw\")) {{ let sc_method = native_value_get(sc_iterator.clone(), runtime::string(\"throw\")); let sc_result = native_value_call_with_this(sc_method, sc_iterator.clone(), vec![native_caught(sc_reason)], \"Iterator.throw\"); if !native_value_test(&sc_result, \"objectInstance\") {{ runtime::throw_type_error(\"Iterator result is not an object\".into()); }} let sc_done = native_value_test(&native_value_get(sc_result.clone(), runtime::string(\"done\")), \"truthy\"); let sc_value = native_value_get(sc_result, runtime::string(\"value\")); if sc_done {{ return {returned}; }} let sc_next_iterator = sc_iterator.clone(); let sc_next_method = sc_next.clone(); runtime::generator_suspend(&sc_generator, move |sc_generator, sc_command| native_dynamic_iterator_step_{index}(sc_generator, sc_next_iterator, sc_next_method, sc_command)); runtime::GeneratorStep::Yielded({yielded}) }} else {{ if native_value_has_key(sc_iterator.clone(), runtime::string(\"return\")) {{ let sc_method = native_value_get(sc_iterator.clone(), runtime::string(\"return\")); let _ = native_value_call_with_this(sc_method, sc_iterator.clone(), Vec::new(), \"Iterator.return\"); }} runtime::throw_type_error(\"The iterator does not provide a 'throw' method.\".into()) }} }},\n\
}} }}\n\
fn native_dynamic_iterator_{index}(sc_source: NativeValue) -> {runtime_type} {{ let sc_iterator = if !native_value_is_array(&sc_source) && native_value_has_key(sc_source.clone(), runtime::string(\"next\")) {{ sc_source }} else {{ let sc_method = native_value_symbol_get(sc_source.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)); native_value_call_with_this(sc_method, sc_source, Vec::new(), \"Symbol.iterator\") }}; let sc_next = native_value_get(sc_iterator.clone(), runtime::string(\"next\")); runtime::generator_new(move |sc_generator, sc_command| native_dynamic_iterator_step_{index}(sc_generator, sc_iterator, sc_next, sc_command)) }}\n"
    );
    let instance = if module.classes.is_empty() {
        ""
    } else {
        "matches!(value, NativeValue::Instance(_)) || "
    };
    // An erased Set feeds a dynamic-yield iterator from its live storage.
    // A Set's iteration completes with `undefined`, which a dynamic return
    // channel also represents.
    let set_source = matches!(**return_type, Type::Void | Type::Undefined | Type::Dyn)
        && module
            .value_types()
            .iter()
            .any(|ty| matches!(ty, Type::Set { .. }));
    let mut definitions = definitions;
    let set_iterator = if set_source
        && **yield_type == Type::Dyn
        && matches!(**return_type, Type::Void | Type::Undefined)
        && matches!(**next_type, Type::Void | Type::Undefined)
    {
        "if let Some(owner) = native_set_storage(value) { let cursor = NativeMapCursor::new(owner.identity()); return runtime::generator_new(move |generator, command| native_set_dynamic_iterator_step(generator, owner, cursor, command)); }".to_string()
    } else if set_source {
        // `new Set(options.liveWorkerIds)` over an erased Set in an
        // `Iterable<string>` slot: walk the live storage, checking each item.
        let item = checked(yield_type, "sc_value", module);
        writeln!(
            definitions,
            "fn native_set_typed_iterator_step_{index}(sc_generator: {runtime_type}, sc_set: runtime::Gc<NativeMap<NativeValue, bool>>, sc_cursor: NativeMapCursor, sc_command: runtime::GeneratorCommand<{next_runtime}, {return_runtime}>) -> runtime::GeneratorStep<{yield_runtime}, {return_runtime}> {{ match sc_command {{ runtime::GeneratorCommand::Next(_) => {{ let sc_index = sc_cursor.index.get(); let sc_value = sc_set.with(|data| data.entries.get(sc_index).map(|(value, _)| value.clone())); if let Some(sc_value) = sc_value {{ sc_cursor.index.set(sc_index + 1); let sc_item = {item}; runtime::generator_suspend(&sc_generator, move |sc_generator, sc_command| native_set_typed_iterator_step_{index}(sc_generator, sc_set, sc_cursor, sc_command)); runtime::GeneratorStep::Yielded(sc_item) }} else {{ runtime::GeneratorStep::Returned(None) }} }}, runtime::GeneratorCommand::Return(sc_value) => runtime::GeneratorStep::Returned(sc_value), runtime::GeneratorCommand::Throw(sc_reason) => runtime::rethrow_caught(sc_reason) }} }}"
        )
        .unwrap();
        format!(
            "if let Some(owner) = native_set_storage(value) {{ let cursor = NativeMapCursor::new(owner.identity()); return runtime::generator_new(move |generator, command| native_set_typed_iterator_step_{index}(generator, owner, cursor, command)); }}"
        )
    } else {
        String::new()
    };
    let check = format!(
        "if let Some(exact) = native_try_{index}(value) {{ return exact; }} {set_iterator} if let NativeValue::String(text) = value {{ return native_dynamic_iterator_{index}(NativeValue::Array(runtime::array_new(runtime::string_code_point_strings(text).into_iter().map(NativeValue::String).collect()))); }} if {instance}native_value_is_array(value) || native_value_has_key(value.clone(), runtime::string(\"next\")) || native_value_has_symbol_key(value.clone(), NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator))) {{ return native_dynamic_iterator_{index}(value.clone()); }}"
    );
    Some((definitions, check))
}

/// Which instances are Agents, and whether each one keeps the native socket
/// methods.
fn http_agent_kinds(module: &Emission<'_>) -> String {
    const SOCKET_METHODS: [&str; 7] = [
        "addRequest",
        "createSocket",
        "createConnection",
        "getName",
        "removeSocket",
        "keepSocketAlive",
        "reuseSocket",
    ];
    if module.classes.is_empty() {
        return "fn native_http_agent_kind(_: &NativeValue) -> Option<bool> { None }
"
        .into();
    }
    let mut out = String::from("fn native_http_agent_kind(value: &NativeValue) -> Option<bool> { let NativeValue::Instance(object) = value else { return None }; match object.with(|instance| instance.kind) {
");
    for (index, class) in module.classes.iter().enumerate() {
        let mut native = true;
        let mut current = Some(class);
        while let Some(owner) = current {
            if matches!(
                owner.name.as_str(),
                "native_builtin_HttpAgent" | "native_builtin_HttpsAgent"
            ) {
                writeln!(out, "{index} => Some({native}),").unwrap();
                break;
            }
            native &= !owner
                .method_names
                .iter()
                .any(|name| SOCKET_METHODS.contains(&name.as_str()));
            current = owner.base.as_deref().and_then(|base| module.class(base));
        }
    }
    out.push_str(
        "_ => None, } }
",
    );
    out
}

fn instance_method_slots(module: &Emission<'_>) -> Vec<(usize, String)> {
    let mut slots = Vec::new();
    for (index, class) in module.classes.iter().enumerate() {
        let mut names = std::collections::BTreeSet::new();
        let mut current = Some(class);
        while let Some(owner) = current {
            names.extend(owner.method_names.iter().cloned());
            current = owner.base.as_deref().and_then(|base| module.class(base));
        }
        slots.extend(
            names
                .into_iter()
                .filter(|name| module.method(&class.name, name).is_some())
                .map(|name| (index, name)),
        );
    }
    slots
}

fn instance_method_owner(module: &Emission<'_>, mut index: usize, name: &str) -> usize {
    loop {
        let class = &module.classes[index];
        if class.method_names.iter().any(|method| method == name) {
            return index;
        }
        let Some(base) = class.base.as_ref() else {
            return index;
        };
        let Some(parent) = module
            .classes
            .iter()
            .position(|candidate| &candidate.name == base)
        else {
            return index;
        };
        index = parent;
    }
}

// Large class hierarchies can otherwise produce a single multi-megabyte
// match. Group consecutive arms into ordinary functions, so MIR and LLVM
// can release each function's scratch space independently.
fn dispatch_groups(
    out: &mut String,
    helpers: &mut String,
    arms: Vec<String>,
    operation: &str,
    signature: &str,
    arguments: &str,
) {
    let invoke = operation == "invoke";
    let mut start = 0;
    let mut bytes = 0;
    for (end, arm) in arms.iter().enumerate() {
        bytes += arm.len();
        if bytes < 96 * 1024 && end + 1 < arms.len() {
            continue;
        }
        if start == 0 && end + 1 == arms.len() && !invoke {
            for arm in &arms {
                out.push_str(arm);
            }
            return;
        }
        let name = format!("native_dispatch_{operation}_{start}");
        let pattern = if invoke {
            format!("NativeValue::InstanceMethod(kind @ {start}..={end}, _)")
        } else {
            format!("{start}..={end}")
        };
        writeln!(out, "{pattern} => {name}(kind,{arguments}),").unwrap();
        writeln!(helpers, "fn {name}(kind:usize,{signature} {{ match kind {{").unwrap();
        for arm in &arms[start..=end] {
            helpers.push_str(arm);
        }
        helpers.push_str("_ => unreachable!(\"validated dispatch group\"), } }\n");
        start = end + 1;
        bytes = 0;
    }
}

// Property reads have one arm per record and array type. Large programs move
// those arms into bounded functions for the same reason as `dispatch_groups`:
// LLVM needs far more than linear time to optimize one enormous match.
fn property_groups(out: &mut String, helpers: &mut String, arms: &[(usize, String)], kind: &str) {
    const LIMIT: usize = 96 * 1024;
    if arms.iter().map(|(_, arm)| arm.len()).sum::<usize>() < LIMIT {
        for (_, arm) in arms {
            out.push_str(arm);
        }
        return;
    }
    let mut pending = arms;
    while !pending.is_empty() {
        let mut bytes = 0;
        let count = pending
            .iter()
            .take_while(|(_, arm)| {
                bytes += arm.len();
                bytes <= LIMIT
            })
            .count()
            .max(1);
        let (group, rest) = pending.split_at(count);
        pending = rest;
        let name = format!("native_builtin_get_{kind}_{}", group[0].0);
        let variants = group
            .iter()
            .map(|(variant, _)| format!("NativeValue::V{variant}(_)"))
            .collect::<Vec<_>>()
            .join("|");
        writeln!(out, "{variants} => {name}(value, key),").unwrap();
        writeln!(
            helpers,
            "fn {name}(value: NativeValue, key: runtime::JsString) -> NativeValue {{ match value {{"
        )
        .unwrap();
        for (_, arm) in group {
            helpers.push_str(arm);
        }
        helpers.push_str("_ => unreachable!(\"validated property group\"), } }\n");
    }
}

const CALLABLE_DISPATCH_GROUP: usize = 64;

fn function_call_body(ty: &Type, module: &Emission<'_>) -> String {
    let Type::Func { params, ret, rest } = ty else {
        unreachable!("callable dispatch only contains function types")
    };
    let function_name = functions::type_name(ty, module);
    // A typed forwarding view is only a compile-time ABI for typed callers.
    // An erased invocation must expose the original JavaScript return value,
    // even when it does not match the view's declared result type.
    let forward_result = "native_value_call_with_this(original, receiver, args, name)";
    let args = params
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if *rest && index + 1 == params.len() {
                let Type::Array { elem } = ty else {
                    unreachable!("validated rest ABI")
                };
                let value = checked_owned(elem, "item", module);
                let value = if **elem == Type::String {
                    format!("runtime::JsString::from({value})")
                } else {
                    value
                };
                return format!(", runtime::array_new(args.map(|item| {value}).collect())");
            }
            format!(
                ", {}",
                checked_owned(ty, "args.next().unwrap_or(NativeValue::Undefined)", module)
            )
        })
        .collect::<String>();
    let call = format!(
        "call_{}_with_this(function, receiver{args})",
        functions::type_name(ty, module)
    );
    let result = if **ret == Type::Void {
        format!("{{ {call}; NativeValue::Undefined }}")
    } else {
        boxed(ret, &call, module)
    };
    format!(
        "{{ let original = function.with(|value| match value {{ {function_name}::Forward {{ original, .. }} => original.clone(), _ => None }}); if let Some(original) = original {{ {forward_result} }} else {{ let mut args = args.into_iter(); {result} }} }}"
    )
}

fn callable_dispatch_definitions(types: &[Type], module: &Emission<'_>, out: &mut String) {
    let callables = types
        .iter()
        .enumerate()
        .filter(|(_, ty)| matches!(ty, Type::Func { .. }))
        .collect::<Vec<_>>();
    for (group, chunk) in callables.chunks(CALLABLE_DISPATCH_GROUP).enumerate() {
        writeln!(out, "fn native_value_call_group_{group}(target: NativeCallableTarget{group}, receiver: NativeValue, args: Vec<NativeValue>, name: &str) -> NativeValue {{ match target {{").unwrap();
        for (index, ty) in chunk {
            let body = function_call_body(ty, module);
            writeln!(
                out,
                "NativeCallableTarget{group}::V{index}(function) => {body},"
            )
            .unwrap();
        }
        out.push_str("} }\n");
    }
    out.push_str("fn native_value_call_compiled(callee: runtime::Gc<NativeCallable>, receiver: NativeValue, args: Vec<NativeValue>, name: &str) -> NativeValue { let target = callee.with(|callable| callable.target.as_ref().expect(\"js-rust: cleared callable target\").clone()); match target {\n");
    for group in 0..callables.len().div_ceil(CALLABLE_DISPATCH_GROUP) {
        writeln!(
            out,
            "NativeCallableTarget::G{group}(target) => native_value_call_group_{group}(target, receiver, args, name),"
        )
        .unwrap();
    }
    if !module.generated.is_empty() {
        out.push_str("NativeCallableTarget::Factory(index) => native_generated_function(index, false),\nNativeCallableTarget::Generated(index) => native_generated_call(index, receiver, args),\n");
    }
    out.push_str("} }\n");
}

// Large structural unions can match thousands of record tags per arm.
// Keep sparse patterns small and encode dense sets as constant bitmaps so
// rustc does not have to lower a separate pattern for every compatible tag.
fn record_tag_bitmap(tags: &[usize]) -> Option<(usize, Vec<u64>)> {
    let first = tags.iter().min()? / 64;
    let last = tags.iter().max()? / 64;
    let len = last - first + 1;
    if tags.len() < 64 || len > tags.len() / 8 {
        return None;
    }
    let mut words = vec![0; len];
    for &tag in tags {
        words[tag / 64 - first] |= 1u64 << (tag % 64);
    }
    Some((first, words))
}

fn record_tag_pattern(tags: &[usize]) -> String {
    if let Some((first, words)) = record_tag_bitmap(tags) {
        format!(
            "_ if {{ const BITS: &[u64] = &{words:?}; BITS.get((*tag / 64).wrapping_sub({first})).is_some_and(|word| *word & (1u64 << (*tag % 64)) != 0) }}"
        )
    } else {
        tags.iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

pub(super) fn definitions(module: &Emission<'_>, out: &mut String) {
    out.push_str(literal_data::SUPPORT);
    out.push_str("thread_local! {\n    static NATIVE_NAVIGATOR: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) };\n    static NATIVE_PROCESS: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) };\n    static NATIVE_GLOBAL_OBJECT: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) };\n    static NATIVE_WEBCRYPTO: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) };\n}\nfn native_navigator_value() -> NativeValue { NativeValue::Object(NATIVE_NAVIGATOR.with(|slot| slot.borrow_mut().get_or_insert_with(|| { let mut entries = Vec::new(); js_data_set(&mut entries, runtime::string(\"userAgent\"), NativeValue::String(runtime::navigator_user_agent())); runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries, hash_index: NativeHashIndex::default() }) }).clone())) }\nfn clear_native_global_object() { clear_native_host_values(); NATIVE_GLOBAL_OBJECT.with(|slot| *slot.borrow_mut() = None); NATIVE_NAVIGATOR.with(|slot| *slot.borrow_mut() = None); NATIVE_PROCESS.with(|slot| *slot.borrow_mut() = None); NATIVE_PROCESS_VERSIONS.with(|slot| *slot.borrow_mut() = None); NATIVE_WEBCRYPTO.with(|slot| *slot.borrow_mut() = None); }\n");
    out.push_str(include_str!("global_object_support.rs"));
    out.push_str(include_str!("host_values_support.rs"));
    let argv = Type::Array {
        elem: Box::new(Type::String),
    };
    let argv = if module.value_types().contains(&argv) {
        box_value(&argv, "argv", module)
    } else {
        "NativeValue::Array(runtime::array_new(runtime::array_values(&argv).into_iter().map(NativeValue::String).collect()))".into()
    };
    writeln!(out, "fn native_process_argv_value() -> NativeValue {{ let argv = runtime::process_argv(); {argv} }}").unwrap();
    if module.process_value {
        out.push_str(include_str!("process_listener_support.rs"));
    } else {
        out.push_str("fn native_process_listener(_: &NativeValue, _: &str, _: &[NativeValue]) -> Option<NativeValue> { None }\n");
    }
    out.push_str("fn native_intl_value() -> NativeValue { let NativeValue::Object(global) = native_global_object() else { unreachable!() }; if let Some(value) = global.with(|data| data.entries.iter().find(|(key, _)| key == \"Intl\").map(|(_, value)| value.clone())) { return value; } let intl = NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"Segmenter\"), NativeValue::Undefined)], hash_index: NativeHashIndex::default() })); global.with_mut(|data| data.entries.push((runtime::string(\"Intl\"), intl.clone()))); intl }\n");
    if module.classes.is_empty() {
        out.push_str("fn native_instance_accessor_key(_: &NativeValue) -> Option<runtime::WeakKey> { None }\n");
    } else {
        out.push_str("fn native_instance_accessor_key(value: &NativeValue) -> Option<runtime::WeakKey> { match value { NativeValue::Instance(object) => Some(runtime::WeakKey::new(object)), _ => None } }\n");
    }
    out.push_str(include_str!("block_list_support.rs"));
    out.push_str(include_str!("ordinary_getters_support.rs"));
    out.push_str(include_str!("callable_views_support.rs"));
    generated_functions::definitions(&module.generated, out);
    out.push_str(include_str!("fs_callbacks_support.rs"));
    out.push_str(include_str!("fs_values_support.rs"));
    out.push_str(include_str!("fs_directories_support.rs"));
    writeln!(
        out,
        "const NATIVE_FS_FUNCTIONS: &[(&str, f64)] = &{:?};",
        crate::builtins::FS_FUNCTIONS
    )
    .unwrap();
    if module.value_types().contains(&Type::Stats) {
        out.push_str(&format!(
            "fn native_box_stats_value(stats: runtime::JsStats) -> NativeValue {{ {} }}\n",
            boxed(&Type::Stats, "stats", module)
        ));
        let index = module
            .value_types()
            .iter()
            .position(|ty| *ty == Type::Stats)
            .expect("Stats value type");
        // `stat.isFile()` through `fs.stat(path, cb)` (isexe): predicate methods.
        out.push_str(&format!(
            "fn native_stats_method_call(owner: &NativeValue, method: u8) -> NativeValue {{ let NativeValue::V{index}(stats) = owner else {{ unreachable!(\"Stats method receiver\") }}; NativeValue::Boolean(match method {{ 0 => runtime::stats_is_file(stats), 1 => runtime::stats_is_directory(stats), 2 => runtime::stats_is_symlink(stats), _ => runtime::stats_is_socket(stats) }}) }}\n"
        ));
    } else {
        out.push_str("#[allow(dead_code)] fn native_box_stats_value(_: runtime::JsStats) -> NativeValue { unreachable!(\"stat callbacks seed the Stats value type\") }\n");
        out.push_str("#[allow(dead_code)] fn native_stats_method_call(_: &NativeValue, _: u8) -> NativeValue { unreachable!(\"Stats methods need the Stats value type\") }\n");
    }
    out.push_str(include_str!("http_server_support.rs"));
    out.push_str(include_str!("dgram_support.rs"));
    out.push_str(include_str!("http_client_support.rs"));
    out.push_str(include_str!("http_agent_support.rs"));
    out.push_str(&http_agent_kinds(module));
    out.push_str(include_str!("bytes_invoke_support.rs"));
    out.push_str(include_str!("data_view_support.rs"));
    out.push_str(include_str!("bytes_expando_support.rs"));
    out.push_str(include_str!("assert_support.rs"));
    out.push_str(include_str!("wasm_support.rs"));
    out.push_str(include_str!("zlib_constants_support.rs"));
    out.push_str(include_str!("node_module_support.rs"));
    node_module_tables(module, out);
    node_functions(module, out);
    out.push_str(include_str!("zlib_handle_support.rs"));
    out.push_str(include_str!("util_inherits_support.rs"));
    out.push_str(include_str!("path_parse_support.rs"));
    out.push_str(include_str!("to_primitive_support.rs"));
    out.push_str(include_str!("tracing_channel_support.rs"));
    if module.module_values {
        out.push_str(include_str!("module_values_support.rs"));
    } else {
        out.push_str("fn clear_native_modules() {}\nfn native_module_host_entries(_: &str, _: &str) -> Vec<(runtime::JsString, NativeValue)> { Vec::new() }\nfn native_module_host_call(_: &str, _: &str, _: &NativeValue, _: &[NativeValue]) -> Option<NativeValue> { None }\n");
    }
    out.push_str(include_str!("http2_constants_table.rs"));
    out.push_str(include_str!("http2_constants_support.rs"));
    out.push_str(include_str!("hrtime_support.rs"));
    out.push_str(include_str!("buffer_encoding_support.rs"));
    out.push_str(include_str!("set_invoke_support.rs"));
    property_delete::definitions(module, out);
    record_construction::definitions(module, out);
    out.push_str(include_str!("../compare_values_support.rs"));
    out.push_str(r#"
fn native_regex_string(regex: runtime::JsRegex) -> runtime::JsString {
    let key = runtime::string("toString");
    if native_value_has_own(native_regex_properties(&regex).clone(), key.clone()) {
        let convert = native_value_get(native_regex_properties(&regex).clone(), key);
        return native_value_string(native_value_call_with_this(convert, NativeValue::Regex(regex), Vec::new(), "toString"));
    }
    runtime::inspect_regex(&regex)
}
"#);
    out.push_str(r#"
#[cold]
#[track_caller]
fn native_string_failed(value: &NativeValue) -> ! {
    if std::env::var_os("JS_RUST_TRACE_TYPES").is_some() {
        eprintln!("js-rust: string conversion of {:?}", std::mem::discriminant(value));
        for frame in runtime::source_stack_frames(None, 12) { eprintln!("js-rust: at {frame}"); }
    }
    runtime::throw_type_error("js-rust: object string conversion requires native ToPrimitive support".into())
}
"#);
    out.push_str("fn native_value_string(value: NativeValue) -> runtime::JsString { match value { NativeValue::Undefined => \"undefined\".into(), NativeValue::Null => \"null\".into(), NativeValue::Number(v) => runtime::JsString::from(js_string_number(v)), NativeValue::Boolean(v) => runtime::JsString::from(v.to_string()), NativeValue::String(v) => v, NativeValue::BigInt(v) => runtime::bigint_to_string(&v), NativeValue::Date(v) => runtime::date_value_to_string(&v), NativeValue::Url(v) => runtime::url_href(&v), NativeValue::Regex(regex) => native_regex_string(regex), NativeValue::FormData(_) => runtime::string(\"[object FormData]\"), NativeValue::FormDataIterator(..) => runtime::string(\"[object FormData Iterator]\"), NativeValue::BlockList(_) => runtime::string(\"[object Object]\"), NativeValue::SearchParams(v) => runtime::search_params_to_string(&v), NativeValue::Symbol(_) => runtime::throw_type_error(\"Cannot convert a Symbol value to a string\".into()), NativeValue::RawJson(_) => runtime::throw_type_error(\"Cannot convert object to primitive value\".into()), other if native_value_error_string(&other).is_some() => native_value_error_string(&other).unwrap(), other if native_value_own_to_string(&other).is_some() => native_value_own_to_string(&other).unwrap(), other if native_value_is_instance(&other) => native_instance_to_string(other), other @ (NativeValue::Object(_) | NativeValue::Record(..)) => native_ordinary_to_string(other), other => native_typed_array_string(&other).or_else(|| native_function_to_string(&other)).or_else(|| native_builtin_tag(&other).or_else(|| native_iterator_tag(&other)).map(|tag| runtime::JsString::from(format!(\"[object {tag}]\")))).unwrap_or_else(|| native_string_failed(&other)) } }\n");
    out.push_str(include_str!("join_values_support.rs"));
    out.push_str(r#"
// The plain-data subset preserves shared references and cycles. Reject
// unsupported native brands instead of silently serializing them as {}.
fn native_structured_clone(value: NativeValue, seen: &mut Vec<(NativeValue, NativeValue)>) -> NativeValue {
    if matches!(value, NativeValue::Null | NativeValue::Undefined | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Number(_) | NativeValue::BigInt(_)) {
        return value;
    }
    if let Some((_, copy)) = seen.iter().find(|(source, _)| native_value_eq(source, &value)) {
        return copy.clone();
    }
    let copy = if native_value_is_array(&value) {
        let NativeValue::Number(length) = native_value_get(value.clone(), "length".into()) else { unreachable!() };
        NativeValue::Array(runtime::array_new(vec![NativeValue::Undefined; length as usize]))
    } else if native_value_plain_record_prototype(&value).is_some() {
        native_ordinary_object_construct(Vec::new())
    } else {
        runtime::throw_error_code("js-rust: structuredClone requires a supported data value".into(), "JSR1031")
    };
    seen.push((value.clone(),copy.clone()));
    let NativeValue::Array(keys) = native_value_keys(value.clone()) else { unreachable!() };
    for key in runtime::array_values(&keys) {
        let NativeValue::String(key) = key else { unreachable!() };
        let field = native_structured_clone(native_value_get(value.clone(),key.clone()), seen);
        if matches!(copy, NativeValue::Array(_)) {
            native_value_set(copy.clone(),key,field);
        } else {
            native_define_ordinary_data_descriptor(&copy, &key, runtime::DataDescriptor {
                value: Some(field), writable: Some(true), enumerable: Some(true), configurable: Some(true)
            });
        }
    }
    copy
}
"#);
    out.push_str(include_str!("inspect_support.rs"));
    out.push_str("fn native_debuglog_value(section: runtime::JsString) -> NativeValue { let wanted = section.to_utf8_lossy().to_ascii_lowercase(); let enabled = std::env::var(\"NODE_DEBUG\").ok().is_some_and(|value| value.split(',').map(str::trim).any(|pattern| { let pattern = pattern.to_ascii_lowercase(); pattern == \"*\" || pattern == wanted || (pattern.ends_with('*') && wanted.starts_with(&pattern[..pattern.len() - 1])) })); NativeValue::DebugLog(section, enabled) }\n");
    out.push_str(include_str!("../querystring_values_support.rs"));
    map_subclass_storage(module, out);
    async_storage_definitions(module, out);
    byte_subclass_definitions(module, out);
    out.push_str(NATIVE_OBJECT_HAS_OWN_PROPERTY);
    out.push_str(NATIVE_TYPED_ARRAY_PROTOTYPES);
    out.push_str("thread_local! { static NATIVE_MODULE_NAMESPACES: std::cell::RefCell<Vec<(runtime::JsString, NativeValue)>> = const { std::cell::RefCell::new(Vec::new()) }; }\n#[allow(dead_code)] fn native_cached_namespace(name: runtime::JsString, build: impl FnOnce() -> NativeValue, refuse: impl FnOnce() -> NativeValue) -> NativeValue { if let Some(value) = NATIVE_MODULE_NAMESPACES.with(|cache| cache.borrow().iter().find(|(key, _)| *key == name).map(|(_, value)| value.clone())) { return value; } let value = build(); if name == \"stream\" { native_value_set(value.clone(), runtime::string(\"Stream\"), value.clone()); } native_complete_namespace(&name.to_utf8_lossy(), &value, refuse()); if name == \"path\" { if let NativeValue::Object(win32) = native_value_get(value.clone(), runtime::string(\"win32\")) { native_define_ordinary_data_descriptor(&NativeValue::Object(win32), &runtime::string(\"posix\"), runtime::DataDescriptor { value: Some(value.clone()), writable: Some(true), enumerable: Some(true), configurable: Some(true) }); } } NATIVE_MODULE_NAMESPACES.with(|cache| cache.borrow_mut().push((name, value.clone()))); value }\n");
    out.push_str(&byte_subclass_guards(
        module,
        include_str!("../map_values_support.rs"),
    ));
    out.push_str(&byte_subclass_guards(
        module,
        include_str!("../erased_array_methods_support.rs"),
    ));
    out.push_str(include_str!("../async_bypass_support.rs"));
    out.push_str(include_str!("../promise_values_support.rs"));
    out.push_str(include_str!("../text_decoder_labels.rs"));
    out.push_str(include_str!("../fetch_values_support.rs"));
    out.push_str(include_str!("../dns_values_support.rs"));
    let types = types(module);
    out.push_str("fn native_querystring_array_values(value: &NativeValue) -> Option<Vec<NativeValue>> { match value { NativeValue::Array(values) | NativeValue::Bound(values) => Some(runtime::array_values(values)),\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && specialized(ty, module)
        {
            let boxed = box_value(elem, "value", module);
            writeln!(
                out,
                "NativeValue::V{index}(values) => Some(runtime::array_values(values).into_iter().map(|value| {boxed}).collect()),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None, } }\n");
    out.push_str("fn native_fetch_body_bytes(value: NativeValue) -> Option<runtime::JsBytes<u8>> { match value { NativeValue::ArrayBuffer(body) => Some(body),\n");
    for (index, ty) in types.iter().enumerate() {
        if *ty == Type::bytes() {
            writeln!(
                out,
                "NativeValue::V{index}(body) => Some(runtime::buffer_from_bytes(&body)),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None, } }\n");
    out.push_str("fn native_file_handle_bytes(value: NativeValue) -> Option<runtime::JsBytes<u8>> { match value { NativeValue::ArrayBuffer(bytes) => Some(bytes),\n");
    for (index, ty) in types.iter().enumerate() {
        if *ty == Type::bytes() {
            writeln!(out, "NativeValue::V{index}(bytes) => Some(bytes),").unwrap();
        }
    }
    out.push_str("_ => None, } }\n");
    // Typed arrays reached as erased values: integer-indexed element writes.
    out.push_str("fn native_typed_array_set(value: &NativeValue, index: f64, field: &NativeValue) -> bool { match value {
");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(out, "NativeValue::V{index}(bytes) => {{ if index < runtime::bytes_len(bytes) {{ runtime::bytes_set(bytes, index, native_compare_number(field)); }} true }},").unwrap();
        }
    }
    out.push_str(
        "_ => false, } }
",
    );
    // Typed arrays reached as erased values: ordinary own-property writes.
    out.push_str("fn native_bytes_expando_store(value: &NativeValue, key: &runtime::JsString, field: &NativeValue) -> bool { match value {
");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Bytes { elem } = ty {
            let buffer = if elem == "u8" {
                "runtime::bytes_is_buffer(bytes)"
            } else {
                "false"
            };
            writeln!(out, "NativeValue::V{index}(bytes) => {{ native_bytes_expando_set(bytes, key.clone(), field.clone(), {buffer}); true }},").unwrap();
        }
    }
    out.push_str(
        "_ => false, } }
",
    );
    // Any erased typed array: %TypedArray%.prototype method dispatch.
    out.push_str("fn native_typed_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> { if !native_typed_generic_method(method) { return None; } match recv {
");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(out, "NativeValue::V{index}(bytes) => native_typed_generic_invoke(bytes, method, args, &|view| NativeValue::V{index}(view)),").unwrap();
        }
    }
    out.push_str("_ => None, } }
fn native_typed_has_method(recv: &NativeValue, method: &str) -> bool { native_typed_generic_method(method) && match recv {
");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(out, "NativeValue::V{index}(_) => true,").unwrap();
        }
    }
    out.push_str(
        "_ => false, } }
",
    );
    // Hash handles reached as erased values (`hashString(hash, buf)` helpers
    // in ssh2's kex): update/digest/copy on the native handle.
    out.push_str("fn native_crypto_hash_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> { if !matches!(method, \"update\" | \"digest\" | \"copy\") { return None; } match recv {
");
    for (index, ty) in types.iter().enumerate() {
        if *ty == Type::CryptoHash {
            writeln!(out, "NativeValue::V{index}(hash) => Some(native_crypto_hash_call(hash, recv, method, args, &|copy| NativeValue::V{index}(copy))),").unwrap();
        }
    }
    out.push_str("_ => None, } }
fn native_crypto_hash_has_method(recv: &NativeValue, method: &str) -> bool { matches!(method, \"update\" | \"digest\" | \"copy\") && match recv {
");
    for (index, ty) in types.iter().enumerate() {
        if *ty == Type::CryptoHash {
            writeln!(out, "NativeValue::V{index}(_) => true,").unwrap();
        }
    }
    out.push_str(
        "_ => false, } }
",
    );
    // Typed Maps reached as erased values (a JSDoc `Map<string, number>`
    // option read through `state.labels?.get(key)`): keys of the view's type
    // address the shared store; other keys are absent, and `set` refuses them.
    out.push_str("fn native_typed_map_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> { if !matches!(method, \"get\" | \"set\" | \"has\" | \"delete\" | \"clear\") { return None; } match recv {\n");
    for (index, ty) in types.iter().enumerate() {
        let Type::Map { key, .. } = ty else { continue };
        if !specialized(ty, module) {
            continue;
        }
        let typed_key = match key.as_ref() {
            Type::String => {
                "match &key { NativeValue::String(key) => Some(key.clone()), _ => None }"
            }
            Type::F64 => {
                "match &key { NativeValue::Number(key) => Some(if *key == 0.0 { 0.0 } else { *key }), _ => None }"
            }
            Type::Bool => "match &key { NativeValue::Boolean(key) => Some(*key), _ => None }",
            Type::Dyn => "Some(native_map_key(key.clone()))",
            _ => continue,
        };
        let hash = super::collections::key_hash(key, "typed");
        let equality = super::collections::key_equality(key);
        writeln!(out, "NativeValue::V{index}(map) => {{ let key = args.first().cloned().unwrap_or(NativeValue::Undefined); let typed = {typed_key}; Some(match method {{ \"get\" => match typed {{ Some(typed) => js_map_get(&map.storage, &typed, {hash}, |a, b| {equality}).unwrap_or(NativeValue::Undefined), None => NativeValue::Undefined }}, \"has\" => NativeValue::Boolean(match typed {{ Some(typed) => js_map_has(&map.storage, &typed, {hash}, |a, b| {equality}), None => false }}), \"delete\" => NativeValue::Boolean(match typed {{ Some(typed) => js_map_delete(&map.storage, &typed, {hash}, |a, b| {equality}), None => false }}), \"set\" => {{ let value = args.get(1).cloned().unwrap_or(NativeValue::Undefined); let _ = (map.read)(&value); match typed {{ Some(typed) => {{ let hash = {hash}; js_map_set(&map.storage, typed, value, hash, |a, b| {equality}); recv.clone() }} None => runtime::throw_error_code(\"js-rust: a typed Map view cannot store a key of another type\".to_owned(), \"JSR1031\") }} }} _ => {{ js_map_clear(&map.storage); NativeValue::Undefined }} }}) }},").unwrap();
    }
    out.push_str("_ => None, } }\nfn native_value_is_typed_map(value: &NativeValue) -> bool { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Map { key, .. } if matches!(key.as_ref(), Type::String | Type::F64 | Type::Bool | Type::Dyn))
            && specialized(ty, module)
        {
            writeln!(out, "NativeValue::V{index}(_) => true,").unwrap();
        }
    }
    out.push_str("_ => false, } }\n");
    // Typed Sets reached as erased values: method dispatch per Set type.
    out.push_str("fn native_set_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> { match recv {
");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Set { .. }) {
            writeln!(
                out,
                "NativeValue::V{index}(set) => native_typed_set_invoke(set, recv, method, args),"
            )
            .unwrap();
        }
    }
    out.push_str(
        "_ => None, } }
",
    );
    out.push_str(
        "fn native_value_is_set(value: &NativeValue) -> bool { match value {
",
    );
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Set { .. }) {
            writeln!(out, "NativeValue::V{index}(_) => true,").unwrap();
        }
    }
    out.push_str(
        "_ => false, } }
",
    );
    out.push_str("fn native_typed_construct(kind: u8, args: &[NativeValue]) -> NativeValue { let mut args = args.iter().cloned(); let source = args.next().unwrap_or(NativeValue::Undefined); let mut bound = || args.next().filter(|value| !matches!(value, NativeValue::Undefined)).map(|value| native_compare_number(&value)); let (offset, length) = (bound(), bound()); match native_reflected_constructor_name(kind) {\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Bytes { elem } = ty {
            let name = match elem.as_str() {
                "i8" => "Int8Array",
                "u16" => "Uint16Array",
                "i16" => "Int16Array",
                "u32" => "Uint32Array",
                "i32" => "Int32Array",
                "f32" => "Float32Array",
                "f64" => "Float64Array",
                _ => continue,
            };
            writeln!(out, "{name:?} => NativeValue::V{index}(native_typed_from_dynamic::<{elem}>(source, offset.is_some(), offset.unwrap_or(0.0), length.is_some(), length.unwrap_or(0.0))),").unwrap();
        }
    }
    out.push_str("name => runtime::throw_error_code(format!(\"js-rust JSR1031: constructing {name} through a value is not ported\"), \"JSR1031\"), } }\n");
    // Represented Uint8Array/Buffer values (not raw ArrayBuffers), for
    // dynamic method calls on byte views.
    // `key?.[Symbol.toStringTag]` on a secret Uint8Array (jose's isCryptoKey)
    // and Object.prototype.toString read TypedArray's [[TypedArrayName]].
    out.push_str(
        "fn native_typed_array_tag(value: &NativeValue) -> Option<&'static str> { match value {
",
    );
    for (index, ty) in types.iter().enumerate() {
        if let Type::Bytes { elem } = ty {
            let name = match elem.as_str() {
                "u8" => "Uint8Array",
                "i8" => "Int8Array",
                "u16" => "Uint16Array",
                "i16" => "Int16Array",
                "u32" => "Uint32Array",
                "i32" => "Int32Array",
                "f32" => "Float32Array",
                "f64" => "Float64Array",
                _ => continue,
            };
            writeln!(out, "NativeValue::V{index}(_) => Some({name:?}),").unwrap();
        }
    }
    out.push_str(
        "_ => None, } }
",
    );
    out.push_str(
        "fn native_value_view_bytes(value: &NativeValue) -> Option<runtime::JsBytes<u8>> { match value { NativeValue::ArrayBuffer(bytes) => Some(bytes.clone()),
",
    );
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(
                out,
                "NativeValue::V{index}(bytes) => Some(runtime::bytes_byte_view(bytes)),"
            )
            .unwrap();
        }
    }
    out.push_str(
        "_ => None, } }
",
    );
    out.push_str(
        "fn native_value_bytes(value: &NativeValue) -> Option<runtime::JsBytes<u8>> { match value {
",
    );
    for (index, ty) in types.iter().enumerate() {
        if *ty == Type::bytes() {
            writeln!(out, "NativeValue::V{index}(bytes) => Some(bytes.clone()),").unwrap();
        }
    }
    out.push_str(
        "_ => None, } }
",
    );
    out.push_str("fn native_u8_from_dynamic(value: NativeValue) -> runtime::JsBytes<u8> { match value { NativeValue::ArrayBuffer(bytes) => runtime::bytes_u8_window_view(&bytes), NativeValue::Array(values) => { let numbers = runtime::array_values(&values).into_iter().map(|value| native_compare_number(&value)).collect::<Vec<_>>(); runtime::bytes_from_array::<u8>(&runtime::array_new(numbers)) },\n");
    for (index, ty) in types.iter().enumerate() {
        match ty {
            Type::Bytes { elem } if elem == "u8" => {
                writeln!(
                    out,
                    "NativeValue::V{index}(bytes) => runtime::bytes_copy(&bytes),"
                )
                .unwrap();
            }
            Type::Bytes { .. } => {
                writeln!(out, "NativeValue::V{index}(bytes) => runtime::bytes_from_array::<u8>(&runtime::bytes_to_array(&bytes)),").unwrap();
            }
            Type::Array { elem } if **elem == Type::F64 && specialized(ty, module) => {
                writeln!(
                    out,
                    "NativeValue::V{index}(values) => runtime::bytes_from_array::<u8>(&values),"
                )
                .unwrap();
            }
            _ => {}
        }
    }
    out.push_str("other => runtime::bytes_alloc::<u8>(native_compare_number(&other)), } }\n");
    out.push_str("thread_local! { static NATIVE_OBJECT_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) }; static NATIVE_ITERATOR_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) }; static NATIVE_MAP_ITERATOR_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) }; static NATIVE_SET_ITERATOR_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) }; static NATIVE_STRING_ITERATOR_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) }; static NATIVE_ARRAY_ITERATOR_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeMap<runtime::JsString, NativeValue>>>> = const { std::cell::RefCell::new(None) }; }\n");
    out.push_str("fn clear_native_object_prototypes() { NATIVE_ERROR_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_PRIMITIVE_PROTOTYPES.with(|slots| *slots.borrow_mut() = [None, None]); NATIVE_TYPED_ARRAY_BASE_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_TYPED_ARRAY_KIND_PROTOTYPES.with(|slots| slots.borrow_mut().clear()); NATIVE_TYPED_ARRAY_PROTOTYPES.with(|slot| *slot.borrow_mut() = None); NATIVE_MATH.with(|slot| *slot.borrow_mut() = None);NATIVE_JSON.with(|slot| *slot.borrow_mut() = None); NATIVE_CTOR_PROTOTYPES.with(|cell| cell.borrow_mut().clear()); NATIVE_ARRAY_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_REFLECT.with(|slot| *slot.borrow_mut() = None); NATIVE_MAP_ITERATOR_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_SET_ITERATOR_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_STRING_ITERATOR_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_ARRAY_ITERATOR_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_ITERATOR_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); NATIVE_OBJECT_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); }\n");
    out.push_str("fn native_object_prototype_value() -> NativeValue { NativeValue::Object(NATIVE_OBJECT_PROTOTYPE.with(|slot| slot.borrow_mut().get_or_insert_with(|| { let object = runtime::Gc::new(NativeMap { null_prototype: true, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }); let value = NativeValue::Object(object.clone()); native_define_ordinary_data_descriptor(&value, &runtime::string(\"constructor\"), runtime::DataDescriptor { value: Some(NativeValue::ObjectConstructor), writable: Some(true), enumerable: Some(false), configurable: Some(true) });native_define_ordinary_data_descriptor(&value, &runtime::string(\"valueOf\"), runtime::DataDescriptor { value: Some(NativeValue::WebConstructor(17)), writable: Some(true), enumerable: Some(false), configurable: Some(true) });native_define_ordinary_data_descriptor(&value, &runtime::string(\"isPrototypeOf\"), runtime::DataDescriptor { value: Some(NativeValue::ObjectIsPrototypeOf), writable: Some(true), enumerable: Some(false), configurable: Some(true) });native_define_ordinary_data_descriptor(&value, &runtime::string(\"toString\"), runtime::DataDescriptor { value: Some(NativeValue::ObjectToString), writable: Some(true), enumerable: Some(false), configurable: Some(true) }); native_define_ordinary_data_descriptor(&value, &runtime::string(\"hasOwnProperty\"), runtime::DataDescriptor { value: Some(NativeValue::ObjectHasOwnProperty), writable: Some(true), enumerable: Some(false), configurable: Some(true) }); for name in NATIVE_LEGACY_ACCESSOR_METHODS { native_define_ordinary_data_descriptor(&value, &runtime::string(name), runtime::DataDescriptor { value: native_legacy_accessor_method(name), writable: Some(true), enumerable: Some(false), configurable: Some(true) }); } object }).clone())) }\n");
    out.push_str("fn native_iterator_prototype_value() -> NativeValue { NativeValue::Object(NATIVE_ITERATOR_PROTOTYPE.with(|slot| slot.borrow_mut().get_or_insert_with(|| { let object = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }); native_set_instance_prototype(&object, native_object_prototype_value()); native_complete_iterator_prototype(&object); object }).clone())) }\n");
    out.push_str("fn native_array_iterator_prototype_value() -> NativeValue { NativeValue::Object(NATIVE_ARRAY_ITERATOR_PROTOTYPE.with(|slot| slot.borrow_mut().get_or_insert_with(|| { let object = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }); native_set_instance_prototype(&object, native_iterator_prototype_value()); object }).clone())) }\n");
    out.push_str(r#"
thread_local! {
    static NATIVE_ARRAY_PROTOTYPE: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}
thread_local! {
    static NATIVE_PRIMITIVE_PROTOTYPES: std::cell::RefCell<[Option<NativeValue>; 2]> = const { std::cell::RefCell::new([None, None]) };
}
fn native_primitive_prototype(string: bool) -> NativeValue {
    let index = usize::from(string);
    if let Some(value) = NATIVE_PRIMITIVE_PROTOTYPES.with(|slots| slots.borrow()[index].clone()) {
        return value;
    }
    let prototype = native_ordinary_object_construct(Vec::new());
    // `String.prototype.replace` reads as the same method a string does.
    for name in NATIVE_STRING_METHOD_NAMES.iter().chain(NATIVE_STRING_HOST_METHODS).filter(|_| string) {
        let key = runtime::string(name);
        native_define_ordinary_data_descriptor(&prototype, &key, runtime::DataDescriptor {
            value: Some(native_value_get(NativeValue::String(runtime::string("")), key.clone())),
            writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    NATIVE_PRIMITIVE_PROTOTYPES.with(|slots| slots.borrow_mut()[index] = Some(prototype.clone()));
    prototype
}
fn native_array_prototype_value() -> NativeValue {
    NATIVE_ARRAY_PROTOTYPE.with(|slot| slot.borrow_mut().get_or_insert_with(||
        NativeValue::Array(runtime::array_new(Vec::new()))
    ).clone())
}
"#);
    out.push_str("fn native_value_get_prototype(value: NativeValue) -> NativeValue { if let NativeValue::Callable(_) = &value && let Some(parent) = native_function_properties(&value).as_ref().and_then(native_instance_prototype) { return parent; } match value { NativeValue::Undefined | NativeValue::Null => runtime::throw_type_error(\"Cannot convert undefined or null to object\".into()), NativeValue::Object(object) | NativeValue::Record(_, object) => if let Some(prototype) = native_instance_prototype(&object) { prototype } else if object.with(|data| data.null_prototype) { NativeValue::Null } else { native_object_prototype_value() },\n");
    out.push_str("NativeValue::Number(_) => native_primitive_prototype(false), NativeValue::String(_) => native_primitive_prototype(true),\n");
    out.push_str("ref array if native_value_is_array(array) => { let proto = native_array_prototype_value(); if native_value_eq(array, &proto) { native_object_prototype_value() } else { proto } },\n");
    out.push_str("NativeValue::ArrayIterator(_) => native_array_iterator_prototype_value(), NativeValue::MapValuesIterator(iterator) => native_collection_iterator_prototype(iterator.with(|it| it.kind)), NativeValue::Date(_) => native_builtin_prototype(78),\n");
    // The prototype of a derived constructor is its live parent constructor.
    // Preserve the parent's identity, including dynamic class factory results.
    if !module.classes.is_empty() {
        // An instance's prototype is its class's materialized prototype
        // object, the same one `Class.prototype` reads.
        out.push_str("NativeValue::Instance(object) => native_error_instance_prototype(object.with(|data| data.class)),\n");
        out.push_str("other if native_value_class(&other).and_then(native_class_function_parent).is_some() => native_value_class(&other).and_then(native_class_function_parent).unwrap(),\n");
        out.push_str("other if native_value_class(&other).is_some() => { let Some(parent) = native_class_parent(native_value_class(&other).unwrap()) else { return NativeValue::WebConstructor(NATIVE_FUNCTION_PROTOTYPE); }; match native_class_layout(parent) {\n");
        for (index, ty) in types.iter().enumerate() {
            if let Type::Classval { class_name } = ty {
                let layout = module
                    .classes
                    .iter()
                    .position(|class| class.name == *class_name)
                    .expect("validated class layout");
                writeln!(out, "{layout} => NativeValue::V{index}(parent),").unwrap();
            }
        }
        out.push_str("_ => NativeValue::Undefined, } },\n");
    }
    // `Object.getPrototypeOf(Object.getPrototypeOf(new Int8Array()))`
    // (safe-stable-stringify): typed arrays inherit a per-kind prototype whose
    // own prototype is %TypedArray%.prototype.
    out.push_str("other if native_typed_array_tag(&other).is_some() => native_typed_array_kind_prototype(native_typed_array_tag(&other).unwrap()),\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Record { .. }) && specialized(ty, module) {
            writeln!(
                out,
                "NativeValue::V{index}(_) => native_object_prototype_value(),"
            )
            .unwrap();
        }
    }
    out.push_str("NativeValue::WebConstructor(NATIVE_FUNCTION_PROTOTYPE) => native_object_prototype_value(), other if native_value_is_function(&other) => NativeValue::WebConstructor(NATIVE_FUNCTION_PROTOTYPE),\n");
    out.push_str("_ => NativeValue::Undefined, } }\n");
    out.push_str(
        "fn native_value_sort_default(value: NativeValue) -> NativeValue { match value {\n",
    );
    out.push_str("NativeValue::Array(array) => { runtime::array_sort_by_snapshot(&array, |left, right| native_value_string(left.clone()).cmp(&native_value_string(right.clone()))); NativeValue::Array(array) },\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Array { elem } if **elem == Type::String) {
            writeln!(out, "NativeValue::V{index}(array) => {{ runtime::array_sort_by_snapshot(&array, |left, right| left.cmp(right)); NativeValue::V{index}(array) }},").unwrap();
        } else if matches!(ty, Type::Array { elem } if **elem == Type::F64) {
            writeln!(out, "NativeValue::V{index}(array) => {{ runtime::array_sort_by_snapshot(&array, |left, right| js_string_number(*left).cmp(&js_string_number(*right))); NativeValue::V{index}(array) }},").unwrap();
        }
    }
    out.push_str("_ => runtime::throw_type_error(\"js-rust: default native array.sort requires a primitive array\".into()), } }\n");
    out.push_str("fn native_value_sort_with(value: NativeValue, comparator: NativeValue) -> NativeValue { match value {\n");
    out.push_str("NativeValue::Array(array) => { runtime::array_sort_by_snapshot(&array, |left, right| native_sort_compare(&comparator, left.clone(), right.clone())); NativeValue::Array(array) },\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let left = boxed(elem, "left.clone()", module);
            let right = boxed(elem, "right.clone()", module);
            writeln!(out, "NativeValue::V{index}(array) => {{ runtime::array_sort_by_snapshot(&array, |left, right| native_sort_compare(&comparator, {left}, {right})); NativeValue::V{index}(array) }},").unwrap();
        }
    }
    out.push_str("_ => runtime::throw_type_error(\"js-rust: array.sort receiver is not a native array\".into()), } }\n");
    out.push_str("fn native_sort_compare(comparator: &NativeValue, left: NativeValue, right: NativeValue) -> std::cmp::Ordering { let result = native_value_call(comparator.clone(), vec![left, right], \"Array.sort comparator\"); let number = native_compare_number(&result); if number < 0.0 { std::cmp::Ordering::Less } else if number > 0.0 { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal } }\n");
    out.push_str("fn native_value_collection_brand(value: &NativeValue, kind: &str) -> bool { match (kind,value) { (\"map\", NativeValue::Map(_)) => true, (\"map\", _) if native_map_subclass_backing(value).is_some() => true,\n");
    for (index, ty) in types.iter().enumerate() {
        let kinds = match ty {
            Type::Bytes { elem } => vec!["bytes".to_string(), format!("bytes.{elem}")],
            Type::Map { .. } => vec!["map".to_string()],
            Type::Set { .. } => vec!["set".to_string()],
            _ => continue,
        };
        if specialized(ty, module) {
            for kind in kinds {
                writeln!(out, "({kind:?}, NativeValue::V{index}(_)) => true,").unwrap();
            }
        }
    }
    out.push_str("_ => false, } }\n");
    out.push_str(
        "fn native_array_from_typed(value: NativeValue) -> runtime::JsArray<f64> { match value {\n",
    );
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) && specialized(ty, module) {
            writeln!(
                out,
                "NativeValue::V{index}(bytes) => runtime::bytes_to_array(&bytes),"
            )
            .unwrap();
        }
    }
    out.push_str(
        "_ => runtime::throw_type_error(\"Array.from requires a typed array\".into()), } }\n",
    );
    array_symbol_definitions(&types, out);
    out.push_str("fn native_value_is_array(value: &NativeValue) -> bool { match value { NativeValue::Array(_) => true,\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Array { elem } if **elem != Type::Dyn)
            || matches!(ty, Type::Record { shape_id } if module.records[*shape_id].tuple && specialized(ty, module))
        {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    out.push_str("_ => false } }\n");
    out.push_str("fn native_value_is_typed_array(value: &NativeValue) -> bool { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) && specialized(ty, module) {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    out.push_str("_ => false } }\n");
    out.push_str("fn native_value_is_u8_array(value: &NativeValue) -> bool { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { elem } if elem == "u8") && specialized(ty, module) {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    out.push_str("_ => false } }\n");
    out.push_str("fn native_map_keys_immediate(value: NativeValue) -> runtime::JsArray<NativeValue> { match value { NativeValue::Map(map) => runtime::array_new(map.with(|map| map.entries.iter().map(|(key, _)| key.clone()).collect())),\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Map { key, .. } = ty
            && specialized(ty, module)
        {
            let boxed_key = boxed(key, "key.clone()", module);
            writeln!(out, "NativeValue::V{index}(map) => runtime::array_new(map.storage.with(|map| map.entries.iter().map(|(key, _)| {boxed_key}).collect())),").unwrap();
        }
    }
    out.push_str("NativeValue::Undefined => runtime::throw_type_error(\"Cannot read properties of undefined (reading 'keys')\".into()), NativeValue::Null => runtime::throw_type_error(\"Cannot read properties of null (reading 'keys')\".into()), _ => native_value_keys_drained(value) } }\n");
    // `[...map]` on an erased Map of any representation (and on a Map
    // subclass instance's backing Map): its live [key, value] entries.
    out.push_str("fn native_map_entries_immediate(value: &NativeValue) -> Option<runtime::JsArray<NativeValue>> { match value { NativeValue::Map(map) => Some(runtime::array_new(map.with(|map| map.entries.iter().map(|(key, value)| NativeValue::Array(runtime::array_new(vec![key.clone(), value.clone()]))).collect()))),\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Map { key, .. } = ty
            && specialized(ty, module)
        {
            let boxed_key = boxed(key, "key.clone()", module);
            writeln!(out, "NativeValue::V{index}(map) => Some(runtime::array_new(map.storage.with(|map| map.entries.iter().map(|(key, value)| NativeValue::Array(runtime::array_new(vec![{boxed_key}, value.clone()]))).collect()))),").unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    // `[...form.keys()]` on any other erased receiver (FormData, user objects):
    // call its own keys() and drain the result through the iterator protocol.
    out.push_str("fn native_value_keys_drained(value: NativeValue) -> runtime::JsArray<NativeValue> { let value = match native_map_subclass_storage(&value, \"keys\") { Some(map) => NativeValue::Map(map), None => value }; if let NativeValue::Map(map) = &value { return runtime::array_new(map.with(|data| data.entries.iter().map(|(key, _)| key.clone()).collect())); } let method = native_value_get(value.clone(), runtime::string(\"keys\")); if !native_value_is_function(&method) { runtime::throw_type_error(\"keys is not a function\".into()); } let result = native_value_call_with_this(method, value, Vec::new(), \"keys\"); native_value_iterable_drained(result) }\nfn native_value_iterable_drained(result: NativeValue) -> runtime::JsArray<NativeValue> { let result = match native_map_subclass_storage(&result, \"@@iterator\") { Some(map) => NativeValue::Map(map), None => result }; if let Some(entries) = native_map_entries_immediate(&result) { return entries; } if let NativeValue::String(text) = &result { return runtime::array_new(runtime::string_code_point_strings(text).into_iter().map(NativeValue::String).collect()); } if let Some(set) = native_set_storage(&result) { return runtime::array_new(set.with(|data| data.entries.iter().map(|(value, _)| value.clone()).collect())); } let factory = native_value_symbol_get(result.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)); if !native_value_is_function(&factory) { runtime::throw_type_error(\"Spread syntax requires ...iterable[Symbol.iterator] to be a function\".into()); } let iterator = native_value_call_with_this(factory, result, Vec::new(), \"Symbol.iterator\"); let next = native_value_get(iterator.clone(), runtime::string(\"next\")); let output = runtime::array_new(Vec::new()); loop { let step = native_value_call_with_this(next.clone(), iterator.clone(), Vec::new(), \"next\"); if !native_value_test(&step, \"objectInstance\") { runtime::throw_type_error(\"Iterator result is not an object\".into()); } if native_value_test(&native_value_get(step.clone(), runtime::string(\"done\")), \"truthy\") { break; } runtime::array_push(&output, native_value_get(step, runtime::string(\"value\"))); } output }\n");
    out.push_str("fn native_array_iterator_first_result(value: NativeValue) -> NativeValue { let length = match native_value_get(value.clone(), runtime::string(\"length\")) { NativeValue::Number(length) => length, _ => unreachable!(\"native array length ABI\"), }; let (value, done) = if length > 0.0 { (native_value_get(value, runtime::string(\"0\")), false) } else { (NativeValue::Undefined, true) }; NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"value\"), value), (runtime::string(\"done\"), NativeValue::Boolean(done))], hash_index: NativeHashIndex::default() })) }\n");
    out.push_str("fn native_array_iterator_next_result(value: NativeValue) -> NativeValue { let (value, done) = match value { NativeValue::Array(array) => if runtime::array_len(&array) > 0.0 { (runtime::array_shift(&array), false) } else { (NativeValue::Undefined, true) },\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let value = boxed(elem, "runtime::array_shift(&array)", module);
            writeln!(out, "NativeValue::V{index}(array) => if runtime::array_len(&array) > 0.0 {{ ({value}, false) }} else {{ (NativeValue::Undefined, true) }},").unwrap();
        }
    }
    out.push_str("_ => runtime::throw_type_error(\"Map iterator storage is not a native array\".into()), }; NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"value\"), value), (runtime::string(\"done\"), NativeValue::Boolean(done))], hash_index: NativeHashIndex::default() })) }\n");
    out.push_str("fn native_value_is_buffer(value: &NativeValue) -> bool { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        if *ty == Type::bytes() {
            writeln!(
                out,
                "NativeValue::V{index}(bytes) => runtime::bytes_is_buffer(bytes),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => false } }\n");
    out.push_str("fn native_builtin_instanceof(value: &NativeValue, constructor: &NativeValue) -> Option<bool> { native_builtin_brand(value, constructor).map(|branded| branded || native_inherits_builtin(value, constructor)) }\nfn native_builtin_brand(value: &NativeValue, constructor: &NativeValue) -> Option<bool> { Some(match constructor { NativeValue::Host(owner, name) => native_host_instanceof(value, owner, name), NativeValue::DateConstructor => matches!(value, NativeValue::Date(_)), NativeValue::Wasm(NativeWasm::Static(index)) => native_wasm_instanceof(value, *index), NativeValue::BufferConstructor(_) => native_value_bytes(value).is_some_and(|bytes| runtime::bytes_is_buffer(&bytes)), NativeValue::AbortSignalConstructor => matches!(value, NativeValue::AbortSignal(_) | NativeValue::AbortControllerAbort(_)), NativeValue::WebConstructor(kind) => match kind { 0 => matches!(value, NativeValue::WebBytesStream(_)), 1 => matches!(value, NativeValue::Object(object) | NativeValue::Record(_, object) if object.with(|data| data.entries.iter().any(|(key, _)| key == \"__blobBytes\"))), 2 => matches!(value, NativeValue::SearchParams(_)), 3 => matches!(value, NativeValue::Object(object) | NativeValue::Record(_, object) if object.with(|data| data.entries.iter().any(|(key, _)| key == \"__fileBrand\"))), 4 => matches!(value, NativeValue::Url(_)), 5 => false, 6 => matches!(value, NativeValue::HttpResponse(_)), 7 => matches!(value, NativeValue::Headers(_)), 8 => matches!(value, NativeValue::FormData(_)), 9 => native_value_bytes(value).is_some(), 10 => native_value_is_array(value), 11 => matches!(value, NativeValue::FetchRequest(_)), 40 => matches!(value, NativeValue::ArrayBuffer(_)), 41 => native_value_is_data_view(value), 42..=51 | 110 => native_typed_array_tag(value)==Some(native_reflected_constructor_name(*kind)), 52 => native_weak_map_owner(value).is_some(), 53 => native_weak_set_table(value).is_some(), 54 => matches!(value,NativeValue::WeakRef(_)), 55 => matches!(value, NativeValue::FinalizationRegistry(_)), 56 => matches!(value,NativeValue::Proxy(_)), 12..=34 | 58..=79 | 80..=106 | 109 | 111..=117 | 120..=199 | 201..=255 => false, 200 => native_value_is_function(value), _ => unreachable!(\"validated Web constructor brand\"), }, _ => return None, }) }\n");
    out.push_str("fn native_value_is_function(value: &NativeValue) -> bool { match value { NativeValue::Host(..) => true, NativeValue::Wasm(wasm) => native_wasm_is_function(wasm), NativeValue::Zlib(zlib) => native_zlib_is_function(zlib), NativeValue::MapConstructor | NativeValue::SetConstructor | NativeValue::Callable(_) | NativeValue::SqliteMethod(..) | NativeValue::FormDataMethod(_) | NativeValue::Deprecated(_) | NativeValue::InstanceMethod(..) | NativeValue::InstanceSymbolMethod(..) | NativeValue::NullConstructor(_) | NativeValue::BufferConstructor(_) | NativeValue::BufferStatic(_) | NativeValue::ObjectConstructor | NativeValue::ObjectIsPrototypeOf | NativeValue::ObjectToString | NativeValue::ObjectHasOwnProperty | NativeValue::TypedArrayToStringTag | NativeValue::ErrorPrototypeToString | NativeValue::FunctionCall | NativeValue::FunctionHasInstance | NativeValue::Fetch | NativeValue::AbortSignalConstructor | NativeValue::WebConstructor(_) | NativeValue::BlobMethod(_, _) | NativeValue::WritableMethod(_, _) | NativeValue::AbortSignalStatic(_) | NativeValue::AbortControllerAbort(_) | NativeValue::WeakRefMethod(_) | NativeValue::FinalizationRegistryMethod(_, _) | NativeValue::Bound(_) | NativeValue::BindIntrinsic | NativeValue::SyncGeneratorMethod(_) | NativeValue::AsyncGeneratorMethod(_) | NativeValue::MapValuesNext | NativeValue::ArrayIteratorNext | NativeValue::IteratorIdentity | NativeValue::DateMethod(_) | NativeValue::StackGetter(_) | NativeValue::StackSetter | NativeValue::FrameMethod(..) | NativeValue::CollectionIteratorFactory(_) | NativeValue::ArrayIteratorFactory | NativeValue::ArraySpliceMethod | NativeValue::ArrayMapMethod | NativeValue::ArrayJoinMethod | NativeValue::ArrayMutationMethod(_) | NativeValue::ArrayPredicateMethod(_) | NativeValue::ArrayDynMethod(_) | NativeValue::ArrayIndexOfMethod | NativeValue::StringMethod(_) | NativeValue::TimerMethod(_) | NativeValue::SearchParamsMethod(_) | NativeValue::BlockListMethod(_) | NativeValue::ChildMethod(_) | NativeValue::ChildStreamMethod(_, _) | NativeValue::FileWriteStreamMethod(_, _) | NativeValue::ProcessWrite(_) | NativeValue::ProcessStdinMethod(_) | NativeValue::ReadlineMethod(_, _) | NativeValue::DiagnosticsChannelMethod(_, _) | NativeValue::TracingChannelMethod(_, _) | NativeValue::DebugLog(_, _) | NativeValue::HttpIncomingMessageConstructor | NativeValue::HttpServerResponseConstructor | NativeValue::NetSocketMethod(_, _) | NativeValue::NetServerMethod(_, _) | NativeValue::DgramSocketMethod(_, _) | NativeValue::HttpClientRequestMethod(_, _, _) | NativeValue::HttpIncomingMethod(_, _) | NativeValue::HttpServerResponseMethod(_, _) | NativeValue::EmitterMethod(_, _) | NativeValue::StatsMethod(_, _) | NativeValue::FileHandleMethod(_, _) | NativeValue::RegexConstructor | NativeValue::DateConstructor | NativeValue::LegacyUnescape | NativeValue::PromiseConstructor | NativeValue::PromiseStaticMethod(_) | NativeValue::PromiseResolve(_) | NativeValue::PromiseReject(_) | NativeValue::Promisified(_) | NativeValue::PromisifyCallback(_) => true,\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { .. }) {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    // Class values standing in for Node built-in constructors
    // (stream.Readable, EventEmitter) have no ordinary prototype object.
    out.push_str("_ => false } }\n#[allow(dead_code)] fn native_value_is_builtin_class(value: &NativeValue) -> bool { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { class_name } if class_name.starts_with("native_builtin_"))
        {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    out.push_str("_ => false } }\nfn native_value_apply_arguments(value: &NativeValue) -> Vec<NativeValue> { match value {\n");
    // Function.apply reads each indexed element from the actual view.
    // A typed-array subarray may have an offset into a much larger buffer.
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(out, "NativeValue::V{index}(bytes) => return (0..runtime::bytes_len(bytes) as usize).map(|i| NativeValue::Number(runtime::bytes_get(bytes, i as f64))).collect(),").unwrap();
        }
    }
    out.push_str("_ => {} } let array = native_array_to_dynamic(value).unwrap_or_else(|| runtime::throw_type_error(\"js-rust: apply requires a native array argument list\".into())); (0..runtime::array_len(&array) as usize).map(|i| runtime::array_get(&array, i as f64)).collect() }\n");
    out.push_str("fn native_array_push_apply(target: NativeValue, source: NativeValue) -> f64 { let values = native_value_apply_arguments(&source); match target { NativeValue::Array(array) => { for value in values { runtime::array_push(&array, value); } runtime::array_len(&array) },\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let value = checked(elem, "value", module);
            writeln!(out, "NativeValue::V{i}(array) => {{ for value in values {{ runtime::array_push(&array, {value}); }} runtime::array_len(&array) }},").unwrap();
        }
    }
    out.push_str("_ => runtime::throw_type_error(\"Array.prototype.push.apply target must be an array\".into()), } }\n");
    out.push_str("fn native_array_mutation_property(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> { let unshift = key == \"unshift\"; match value { NativeValue::Array(array) => Some(runtime::array_property_get(array, key).unwrap_or(NativeValue::ArrayMutationMethod(unshift))),\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = boxed(elem, "value", module);
            writeln!(out, "NativeValue::V{i}(array) => Some(runtime::array_property_get(array, key).map(|value| {item}).unwrap_or(NativeValue::ArrayMutationMethod(unshift))),").unwrap();
        }
    }
    out.push_str("_ => None } }\nfn native_array_mutation_call(receiver: NativeValue, args: Vec<NativeValue>, unshift: bool) -> NativeValue { match receiver { NativeValue::Array(array) => { let length = if unshift { runtime::array_unshift(&array, args) } else { for value in args { runtime::array_push(&array, value); } runtime::array_len(&array) }; NativeValue::Number(length) },\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = checked(elem, "&value", module);
            writeln!(out, "NativeValue::V{i}(array) => {{ let values = args.into_iter().map(|value| {item}).collect::<Vec<_>>(); let length = if unshift {{ runtime::array_unshift(&array, values) }} else {{ for value in values {{ runtime::array_push(&array, value); }} runtime::array_len(&array) }}; NativeValue::Number(length) }},").unwrap();
        }
    }
    out.push_str("receiver => native_array_like_mutate(&receiver, if unshift { \"unshift\" } else { \"push\" }, args), } }\n");
    out.push_str("fn native_array_map_property(value: &NativeValue) -> Option<NativeValue> { let key = runtime::string(\"map\"); match value { NativeValue::Array(array) => Some(runtime::array_property_get(array, &key).unwrap_or(NativeValue::ArrayMapMethod)),\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = boxed(elem, "value", module);
            writeln!(out, "NativeValue::V{i}(array) => Some(runtime::array_property_get(array, &key).map(|value| {item}).unwrap_or(NativeValue::ArrayMapMethod)),").unwrap();
        }
    }
    out.push_str("_ => None } }\nfn native_set_storage(value: &NativeValue) -> Option<runtime::Gc<NativeMap<NativeValue, bool>>> { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Set { .. }) {
            writeln!(
                out,
                "NativeValue::V{index}(set) => Some(set.storage.clone()),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    let arrays = types
        .iter()
        .enumerate()
        .filter(|(_, ty)| matches!(ty, Type::Array { elem } if **elem != Type::Dyn));
    let mut arms = String::new();
    let mut used = String::new();
    for (i, _) in arrays {
        writeln!(
            arms,
            "NativeValue::V{i}(array) => runtime::array_weak_key(array),"
        )
        .unwrap();
        writeln!(
            used,
            "NativeValue::V{i}(array) => runtime::array_was_weak_key(array),"
        )
        .unwrap();
    }
    writeln!(out, "/// Named array properties with attributes live beside the array's elements.
fn native_array_weak_key(value: &NativeValue) -> Option<runtime::WeakKey> {{ Some(match value {{ NativeValue::Array(array) => runtime::array_weak_key(array),\n{arms}_ => return None }}) }}
fn native_array_was_weak_key(value: &NativeValue) -> Option<bool> {{ Some(match value {{ NativeValue::Array(array) => runtime::array_was_weak_key(array),\n{used}_ => return None }}) }}").unwrap();
    let mut arms = String::new();
    for (i, ty) in types.iter().enumerate() {
        if !specialized(ty, module) {
            continue;
        }
        match ty {
            Type::Map { .. } | Type::Set { .. } => writeln!(
                arms,
                "NativeValue::V{i}(value) => runtime::WeakKey::new(&value.storage),"
            )
            .unwrap(),
            Type::Bytes { .. } | Type::Promise { .. } => writeln!(
                arms,
                "NativeValue::V{i}(value) => runtime::WeakKey::new(value),"
            )
            .unwrap(),
            _ => {}
        }
    }
    writeln!(out, "/// The identity a WeakMap or WeakSet holds an object by; `None` for primitives.
fn native_value_weak_key(value: &NativeValue) -> Option<runtime::WeakKey> {{ let key = native_value_identity(value); if key.is_none() && !matches!(value, NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::BigInt(_) | NativeValue::String(_)) {{ runtime::throw_type_error(\"js-rust: WeakMap key representation is not ported\".into()) }} key }}
/// The identity of an object whose representation has one.
fn native_value_identity(value: &NativeValue) -> Option<runtime::WeakKey> {{ if let Some(key) = native_getter_registry_key(value) {{ return Some(key); }} Some(match value {{ NativeValue::Map(value) => runtime::WeakKey::new(value), NativeValue::Promise(value) => runtime::WeakKey::new(value), NativeValue::Regex(regex) => return native_value_identity(native_regex_properties(regex)),\n{arms}_ => return None }}) }}").unwrap();
    out.push_str("fn native_array_join_property(value: &NativeValue) -> Option<NativeValue> { let key = runtime::string(\"join\"); match value { NativeValue::Array(array) => Some(runtime::array_property_get(array, &key).unwrap_or(NativeValue::ArrayJoinMethod)),\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = boxed(elem, "value", module);
            writeln!(out, "NativeValue::V{i}(array) => Some(runtime::array_property_get(array, &key).map(|value| {item}).unwrap_or(NativeValue::ArrayJoinMethod)),").unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    out.push_str("fn native_array_own_property(value: &NativeValue, key: &runtime::JsString) -> Option<Option<NativeValue>> { match value { NativeValue::Array(array) => Some(if key == \"raw\" && runtime::array_is_template_frozen(array) { runtime::array_raw(array).map(NativeValue::Array) } else { runtime::array_property_get(array, key) }),\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = boxed(elem, "value", module);
            let raw = boxed(ty, "raw", module);
            writeln!(out, "NativeValue::V{i}(array) => Some(if key == \"raw\" && runtime::array_is_template_frozen(array) {{ runtime::array_raw(array).map(|raw| {raw}) }} else {{ runtime::array_property_get(array, key).map(|value| {item}) }}),").unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    let array_descriptor = |element: &str, raw: &str| {
        format!(
            "runtime::array_own_descriptor(array, key).map(|descriptor| {{ let value = match descriptor.value {{ runtime::ArrayOwnValue::Element(item) => {element}, runtime::ArrayOwnValue::Undefined => NativeValue::Undefined, runtime::ArrayOwnValue::Length(length) => NativeValue::Number(length), runtime::ArrayOwnValue::Raw(raw) => {raw}, }}; runtime::OrdinaryProperty::Data(runtime::DataProperty {{ value, writable: descriptor.writable, enumerable: descriptor.enumerable, configurable: descriptor.configurable }}) }})"
        )
    };
    writeln!(out, "fn native_array_own_descriptor(value: &NativeValue, key: &runtime::JsString) -> Option<runtime::OrdinaryProperty<NativeValue>> {{ match value {{ NativeValue::Array(array) => {},", array_descriptor("item", "NativeValue::Array(raw)")).unwrap();
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let element = boxed(elem, "item", module);
            let raw = boxed(ty, "raw", module);
            writeln!(
                out,
                "NativeValue::V{i}(array) => {},",
                array_descriptor(&element, &raw)
            )
            .unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    out.push_str("fn native_array_is_template_frozen(value: &NativeValue) -> bool { match value { NativeValue::Array(array) => runtime::array_is_template_frozen(array),\n");
    for (i, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Array { elem } if **elem != Type::Dyn) {
            writeln!(
                out,
                "NativeValue::V{i}(array) => runtime::array_is_template_frozen(array),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => false } }\n");
    out.push_str("fn native_array_to_string(receiver: NativeValue) -> NativeValue { let own = native_array_own_property(&receiver, &runtime::string(\"toString\")).expect(\"validated array receiver\"); if let Some(method) = own { return native_value_call_with_this(method, receiver, vec![], \"toString\"); } let join = native_array_join_property(&receiver).expect(\"validated array receiver\"); if native_value_is_function(&join) { native_value_call_with_this(join, receiver, vec![], \"join\") } else { native_object_to_string(receiver) } }\n");
    // Erased `array.shift()` / `array.pop()` (Emscripten drains its init
    // callback queues with `queue.shift()`): undefined for an empty array.
    out.push_str("fn native_array_shift_pop(value: &NativeValue, shift: bool) -> NativeValue { match value { NativeValue::Array(array) => { if runtime::array_len(array) == 0.0 { NativeValue::Undefined } else if shift { runtime::array_shift_optional(array).unwrap_or(NativeValue::Undefined) } else { runtime::array_pop(array) } },\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = boxed(elem, "value", module);
            writeln!(out, "NativeValue::V{i}(array) => {{ if runtime::array_len(array) == 0.0 {{ NativeValue::Undefined }} else {{ let value = if shift {{ runtime::array_shift_optional(array) }} else {{ Some(runtime::array_pop(array)) }}; match value {{ Some(value) => {item}, None => NativeValue::Undefined }} }} }},").unwrap();
        }
    }
    out.push_str("receiver => native_array_like_mutate(receiver, if shift { \"shift\" } else { \"pop\" }, Vec::new()) } }\n");
    out.push_str("fn native_array_map_length(value: &NativeValue) -> f64 { match value { NativeValue::Array(array) => runtime::array_len(array),\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            writeln!(
                out,
                "NativeValue::V{i}(array) => runtime::array_len(array),"
            )
            .unwrap();
        } else if let Type::Record { shape_id } = ty
            && module.records[*shape_id].tuple
            && specialized(ty, module)
        {
            writeln!(
                out,
                "NativeValue::V{i}(..) => {}.0,",
                module.records[*shape_id].fields.len()
            )
            .unwrap();
        }
    }
    out.push_str("_ => native_array_like_length(value) } }\nfn native_array_map_slot(value: &NativeValue, index: f64) -> Option<NativeValue> { match value { NativeValue::Array(array) => match runtime::array_state(array, index) { 0.0 => None, 2.0 => Some(NativeValue::Undefined), _ => Some(runtime::array_get(array, index)) },\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let item = boxed(elem, "runtime::array_get(array, index)", module);
            writeln!(out, "NativeValue::V{i}(array) => match runtime::array_state(array, index) {{ 0.0 => None, 2.0 => Some(NativeValue::Undefined), _ => Some({item}) }},").unwrap();
        } else if let Type::Record { shape_id } = ty
            && module.records[*shape_id].tuple
            && specialized(ty, module)
        {
            writeln!(out, "NativeValue::V{i}(..) => Some(native_value_get(value.clone(), runtime::JsString::from((index as usize).to_string()))),").unwrap();
        }
    }
    out.push_str("_ => native_array_like_slot(value, index) } }\nfn native_array_predicate(receiver: NativeValue, args: Vec<NativeValue>, every: bool) -> NativeValue { let name = if every { \"Array.prototype.every\" } else { \"Array.prototype.some\" }; let length = native_array_map_length(&receiver); let callback = args.first().cloned().unwrap_or(NativeValue::Undefined); if !native_value_is_function(&callback) { runtime::throw_type_error(format!(\"{name} callback is not a function\")); } let this_arg = args.get(1).cloned().unwrap_or(NativeValue::Undefined); for index in 0..length as usize { if let Some(value) = native_array_map_slot(&receiver, index as f64) { let result = native_value_call_with_this(callback.clone(), this_arg.clone(), vec![value, NativeValue::Number(index as f64), receiver.clone()], name); let truthy = native_value_test(&result, \"truthy\"); if every && !truthy { return NativeValue::Boolean(false); } if !every && truthy { return NativeValue::Boolean(true); } } } NativeValue::Boolean(every) }\nfn native_array_map(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue { let length = native_array_map_length(&receiver); let callback = args.first().cloned().unwrap_or(NativeValue::Undefined); if !native_value_is_function(&callback) { runtime::throw_type_error(\"Array.prototype.map callback is not a function\".into()); } let this_arg = args.get(1).cloned().unwrap_or(NativeValue::Undefined); let result = runtime::array_new::<NativeValue>(Vec::new()); runtime::array_set_length(&result, length); for index in 0..length as usize { if let Some(value) = native_array_map_slot(&receiver, index as f64) { let mapped = native_value_call_with_this(callback.clone(), this_arg.clone(), vec![value, NativeValue::Number(index as f64), receiver.clone()], \"Array.prototype.map\"); if matches!(mapped, NativeValue::Undefined) { runtime::array_set_undefined(&result, index as f64); } else { runtime::array_set(&result, index as f64, mapped); } } } NativeValue::Array(result) }\n");
    out.push_str("fn native_array_join(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue { let length = native_array_map_length(&receiver) as usize; let separator = match args.first() { None | Some(NativeValue::Undefined) => runtime::string(\",\"), Some(value) => native_value_string(value.clone()) }; let _guard = match native_join_guard(&receiver) { Ok(guard) => guard, Err(()) => return NativeValue::String(runtime::string(\"\")), }; let mut output = runtime::JsStringBuilder::new(); for index in 0..length { if index != 0 { output.push_str(&separator); } if let Some(value) = native_array_map_slot(&receiver, index as f64) { if !matches!(value, NativeValue::Undefined | NativeValue::Null) { output.push_str(&native_join_element_string(value)); } } } NativeValue::String(output.finish()) }\n");
    out.push_str(
        r#"
fn native_array_index_of(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let NativeValue::Array(array) = receiver else {
        // Specialized (typed) arrays and array-like receivers.
        let length = native_array_map_length(&receiver);
        if length == 0.0 { return NativeValue::Number(-1.0); }
        let search = args.first().cloned().unwrap_or(NativeValue::Undefined);
        let from = args.get(1).map(native_compare_number).unwrap_or(0.0);
        let from = if from.is_nan() { 0.0 } else { from.trunc() };
        if from >= length { return NativeValue::Number(-1.0); }
        let first = if from < 0.0 { (length + from).max(0.0) } else { from };
        for index in first as usize..length as usize {
            if let Some(value) = native_array_map_slot(&receiver, index as f64)
                && native_value_eq(&value, &search)
            {
                return NativeValue::Number(index as f64);
            }
        }
        return NativeValue::Number(-1.0);
    };
    let length = runtime::array_len(&array);
    if length == 0.0 { return NativeValue::Number(-1.0); }
    let search = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let from = args.get(1).map(native_compare_number).unwrap_or(0.0);
    let from = if from.is_nan() { 0.0 } else { from.trunc() };
    if from >= length { return NativeValue::Number(-1.0); }
    let first = if from < 0.0 { (length + from).max(0.0) } else { from };
    for index in first as usize..length as usize {
        let index = index as f64;
        let value = match runtime::array_state(&array, index) {
            0.0 => continue,
            2.0 => NativeValue::Undefined,
            _ => runtime::array_get(&array, index),
        };
        if native_value_eq(&value, &search) { return NativeValue::Number(index); }
    }
    NativeValue::Number(-1.0)
}
"#,
    );
    out.push_str(include_str!("string_split_support.rs"));
    out.push_str("#[derive(Clone)]\nenum NativeValue { Host(&'static str, &'static str), Wasm(NativeWasm), Zlib(NativeZlib), SyncGeneratorMethod(u8), AsyncGeneratorMethod(u8), MapValuesIterator(runtime::Gc<NativeMapValuesIterator>), MapValuesNext, ArrayIteratorNext, IteratorIdentity, ObjectConstructor, ObjectIsPrototypeOf, ObjectToString, ObjectHasOwnProperty, TypedArrayToStringTag, ErrorPrototypeToString, FunctionCall, FunctionHasInstance, InstanceMethod(usize, usize), InstanceSymbolMethod(usize, runtime::JsSymbol), InstanceSymbolGetter(usize), Callable(runtime::Gc<NativeCallable>), NullConstructor(runtime::Gc<NativeRecordData>), BufferConstructor(runtime::Gc<NativeRecordData>), BufferStatic(u8), Record(usize, runtime::Gc<NativeRecordData>), Proxy(runtime::Gc<NativeProxy>), WeakRef(runtime::Gc<NativeMap<runtime::JsString, NativeValue>>), WeakRefMethod(runtime::Gc<NativeMap<runtime::JsString, NativeValue>>), FinalizationRegistry(runtime::Gc<NativeMap<runtime::JsString, NativeValue>>), FinalizationRegistryMethod(runtime::Gc<NativeMap<runtime::JsString, NativeValue>>, u8), Undefined, Null, Number(f64), BigInt(runtime::JsBigInt), Boolean(bool), String(runtime::JsString), RawJson(runtime::JsRawJson), Regex(runtime::JsRegex), RegexConstructor, DateConstructor, LegacyUnescape, Date(runtime::JsDate), Url(runtime::JsUrl), Symbol(runtime::JsSymbol), ArrayBuffer(runtime::JsBytes<u8>), WebBytesStream(runtime::JsWebStream<runtime::JsBytes<u8>>), WebBytesReader(runtime::JsWebReader<runtime::JsBytes<u8>>), WebBytesController(runtime::JsWebStream<runtime::JsBytes<u8>>), TextDecoderStream(f64), WebTextStream(runtime::JsWebStream<runtime::JsString>), WebTextReader(runtime::JsWebReader<runtime::JsString>), HttpResponse(runtime::JsHttpRequest), FetchRequest(runtime::JsHttpRequest), Headers(runtime::JsHttpRequest), AbortSignal(runtime::JsAbortSignal<NativeValue>), AbortControllerAbort(runtime::JsAbortSignal<NativeValue>), AbortSignalConstructor, WebConstructor(u8), AbortSignalStatic(u8), Fetch, Promise(runtime::JsPromise<NativeValue>), PromiseResolve(runtime::JsPromise<NativeValue>), PromiseReject(runtime::JsPromise<NativeValue>), Promisified(Box<NativeValue>), PromisifyCallback(runtime::JsPromise<NativeValue>), PromiseConstructor, SetConstructor, PromiseStaticMethod(u8), DiagnosticsChannel(f64), DiagnosticsChannelMethod(f64, u8), TracingChannel(f64), TracingChannelMethod(f64, u8), DebugLog(runtime::JsString, bool), Object(runtime::Gc<NativeMap<runtime::JsString, NativeValue>>), Map(runtime::Gc<NativeMap<NativeValue, NativeValue>>), Array(runtime::JsArray<NativeValue>), ArrayIterator(runtime::JsArrayIterator<NativeValue>), ArrayIteratorFactory, CollectionIteratorFactory(u8), StackGetter(std::rc::Rc<Vec<runtime::SourceStackFrame>>), StackSetter, FrameMethod(std::rc::Rc<runtime::SourceStackFrame>, &'static str), DateMethod(u8), Bound(runtime::JsArray<NativeValue>), BindIntrinsic, ArraySpliceMethod, ArrayMapMethod, ArrayJoinMethod, ArrayMutationMethod(bool), ArrayPredicateMethod(bool), ArrayDynMethod(u8), ArrayIndexOfMethod, StringMethod(u8), TimerMethod(u8), MapConstructor, ProcessWrite(u8), ProcessStdinMethod(u8), Readline(f64), ReadlineMethod(f64, u8), NetSocketMethod(runtime::JsNetSocket, u8), NetServerMethod(runtime::JsNetServer, u8), DgramSocketMethod(runtime::JsDgramSocket, u8), HttpClientRequestMethod(runtime::JsHttpClientRequest, runtime::Gc<NativeMap<runtime::JsString, NativeValue>>, u8), HttpIncomingMethod(runtime::JsHttpRequest, u8), HttpServerResponseMethod(runtime::JsHttpResponse, u8), EmitterMethod(Box<NativeValue>, u8), StatsMethod(Box<NativeValue>, u8), FileHandleMethod(runtime::JsFileHandle, u8),\n");
    out.push_str("HttpIncomingMessageConstructor, HttpServerResponseConstructor, SearchParams(runtime::JsSearchParams), SearchParamsIterator(runtime::JsSearchParams, std::rc::Rc<std::cell::Cell<usize>>, u8), SearchParamsMethod(u8), BlockList(NativeBlockList), BlockListMethod(u8), ChildMethod(runtime::JsChild), ChildStreamMethod(runtime::JsChildStream, u8), FileWriteStreamMethod(runtime::JsChildWriter, u8),\n");
    out.push_str("BlobMethod(runtime::JsBytes<u8>, u8),\n");
    out.push_str("WritableMethod(Box<NativeValue>, u8),\n");
    out.push_str("SqliteMethod(Box<NativeValue>, u8),\n");
    out.push_str("Deprecated(runtime::JsArray<NativeValue>),\n");
    out.push_str("FormData(runtime::JsArray<NativeValue>), FormDataMethod(u8), FormDataIterator(runtime::JsArray<NativeValue>, runtime::JsArray<NativeValue>, u8),\n");
    if !module.classes.is_empty() {
        out.push_str("Instance(runtime::Gc<NativeInstance>),\n");
    }
    for (i, ty) in types
        .iter()
        .enumerate()
        .filter(|(_, t)| specialized(t, module))
    {
        writeln!(out, "V{i}({}),", rust_type(ty.clone(), module)).unwrap();
    }
    out.push_str("}\n");
    if !module.classes.is_empty() {
        out.push_str(
            "fn native_value_class(value: &NativeValue) -> Option<NativeClass> { match value {\n",
        );
        for (index, _) in types
            .iter()
            .enumerate()
            .filter(|(_, ty)| matches!(ty, Type::Classval { .. }))
        {
            writeln!(out, "NativeValue::V{index}(class) => Some(*class),").unwrap();
        }
        out.push_str("_ => None, } }\n");
    }
    // The class dispatch behind `new value(...list)`.
    let list_constructor = module
        .functions
        .iter()
        .find(|function| function.name.starts_with("native_class_list_construct_"))
        .filter(|_| !module.classes.is_empty());
    match list_constructor {
        Some(construct) => {
            out.push_str("fn native_construct_class(constructor: &NativeValue, args: &[NativeValue]) -> Option<NativeValue> { let class = native_value_class(constructor); if class.is_none() && !matches!(constructor, NativeValue::SetConstructor | NativeValue::PromiseConstructor) { return None; } let list = NativeValue::Array(runtime::array_new(args.to_vec())); if let Some(class) = class { match native_class_layout(class) {\n");
            for function in &module.functions {
                if !function.name.starts_with("native_class_construct_") {
                    continue;
                }
                let Some(Type::Classval { class_name }) =
                    function.params.first().map(|param| &param.r#type)
                else {
                    continue;
                };
                let index = module
                    .classes
                    .iter()
                    .position(|class| class.name == *class_name)
                    .expect("validated constructed class");
                writeln!(
                    out,
                    "{index} => return Some({}(class, list)),",
                    function.name
                )
                .unwrap();
            }
            writeln!(
                out,
                "_ => {{}} }} }} Some({}(constructor.clone(), runtime::JsString::literal(\"js-rust JSR1031: this class cannot be constructed from a run-time argument list\"), list)) }}",
                construct.name
            )
        }
        None => writeln!(
            out,
            "fn native_construct_class(_: &NativeValue, _: &[NativeValue]) -> Option<NativeValue> {{ None }}"
        ),
    }
    .unwrap();
    let callables = types
        .iter()
        .enumerate()
        .filter(|(_, ty)| matches!(ty, Type::Func { .. }))
        .collect::<Vec<_>>();
    for (group, chunk) in callables.chunks(CALLABLE_DISPATCH_GROUP).enumerate() {
        writeln!(out, "#[derive(Clone)]\nenum NativeCallableTarget{group} {{").unwrap();
        for (i, ty) in chunk {
            writeln!(out, "V{i}({}),", rust_type((*ty).clone(), module)).unwrap();
        }
        writeln!(out, "}}\nimpl runtime::Trace for NativeCallableTarget{group} {{ fn trace(&self, tracer: &mut runtime::Tracer<'_>) {{ match self {{").unwrap();
        for (i, _) in chunk {
            writeln!(out, "Self::V{i}(value) => tracer.edge(value),").unwrap();
        }
        out.push_str("} } }\n");
    }
    {
        // `fn.name` reads: map a callable value back to its IR function.
        let mut arms = String::new();
        let mut originals = String::new();
        if !module.generated.is_empty() {
            let compiled =
                "NativeCallableTarget::Factory(_) | NativeCallableTarget::Generated(_) => None, ";
            arms.push_str(compiled);
            originals.push_str(compiled);
        }
        for (group, chunk) in callables.chunks(CALLABLE_DISPATCH_GROUP).enumerate() {
            for (i, ty) in chunk {
                let name = functions::type_name(ty, module);
                arms.push_str(&format!(
                    "NativeCallableTarget::G{group}(NativeCallableTarget{group}::V{i}(function)) => function_index_{name}(function), "
                ));
                originals.push_str(&format!(
                    "NativeCallableTarget::G{group}(NativeCallableTarget{group}::V{i}(function)) => function_original_{name}(function), "
                ));
            }
        }
        if callables.is_empty() {
            out.push_str("fn native_callable_target_index(_: &NativeCallable) -> Option<usize> { None }\nfn native_callable_original(_: &NativeCallable) -> Option<NativeValue> { None }\n");
        } else {
            writeln!(out, "fn native_callable_target_index(callable: &NativeCallable) -> Option<usize> {{ match &callable.target {{ Some(target) => match target {{ {arms} }}, None => None }} }}").unwrap();
            writeln!(out, "fn native_callable_original(callable: &NativeCallable) -> Option<NativeValue> {{ match &callable.target {{ Some(target) => match target {{ {originals} }}, None => None }} }}").unwrap();
        }
        functions::index_definitions(module, out);
    }
    out.push_str("#[derive(Clone)]\nenum NativeCallableTarget {\n");
    if !module.generated.is_empty() {
        out.push_str("Factory(usize), Generated(usize),\n");
    }
    for group in 0..callables.len().div_ceil(CALLABLE_DISPATCH_GROUP) {
        writeln!(out, "G{group}(NativeCallableTarget{group}),").unwrap();
    }
    out.push_str("}\nimpl runtime::Trace for NativeCallableTarget { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { match self {\n");
    if !module.generated.is_empty() {
        out.push_str("Self::Factory(_) | Self::Generated(_) => {},\n");
    }
    for group in 0..callables.len().div_ceil(CALLABLE_DISPATCH_GROUP) {
        writeln!(
            out,
            "Self::G{group}(target) => runtime::Trace::trace(target, tracer),"
        )
        .unwrap();
    }
    if callables.is_empty() {
        // An empty enum is uninhabited, but Rust conservatively treats a
        // reference to it as inhabited for exhaustiveness checking.
        out.push_str("_ => unreachable!(\"empty native callable target\"),\n");
    }
    out.push_str("} } }\nstruct NativeCallable { target: Option<NativeCallableTarget>, properties: Option<runtime::Gc<NativeRecordData>> }\nimpl runtime::Trace for NativeCallable { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { if let Some(target) = &self.target { runtime::Trace::trace(target, tracer); } if let Some(properties) = &self.properties { tracer.edge(properties); } } }\nimpl runtime::ClearEdges for NativeCallable { fn clear_edges(&mut self) { self.target = None; self.properties = None; } }\n");
    out.push_str("fn native_box_web_bytes(value: runtime::JsBytes<u8>) -> NativeValue { native_bytes_value(value) }\n");
    out.push_str("fn native_web_read_result(value: Option<runtime::JsBytes<u8>>) -> NativeValue { let object = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }); object.with_mut(|data| match value { Some(bytes) => { native_record_define(&mut data.entries, runtime::string(\"done\"), NativeValue::Boolean(false)); native_record_define(&mut data.entries, runtime::string(\"value\"), native_box_web_bytes(bytes)); }, None => { native_record_define(&mut data.entries, runtime::string(\"done\"), NativeValue::Boolean(true)); native_record_define(&mut data.entries, runtime::string(\"value\"), NativeValue::Undefined); } }); NativeValue::Object(object) }\nfn native_web_text_read_result(value: Option<runtime::JsString>) -> NativeValue { let object = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }); object.with_mut(|data| match value { Some(text) => { native_record_define(&mut data.entries, runtime::string(\"done\"), NativeValue::Boolean(false)); native_record_define(&mut data.entries, runtime::string(\"value\"), NativeValue::String(text)); }, None => { native_record_define(&mut data.entries, runtime::string(\"done\"), NativeValue::Boolean(true)); native_record_define(&mut data.entries, runtime::string(\"value\"), NativeValue::Undefined); } }); NativeValue::Object(object) }\n");
    out.push_str(include_str!("stream_values_support.rs"));
    out.push_str(include_str!("crypto_sign_support.rs"));
    out.push_str(include_str!("webcrypto_hmac_support.rs"));
    out.push_str(include_str!("constructor_values_support.rs"));
    out.push_str(include_str!("math_value_support.rs"));
    out.push_str(include_str!("crypto_lists_support.rs"));
    out.push_str(include_str!("crypto_one_shot_support.rs"));
    out.push_str("fn native_readline_create(_options: NativeValue) -> NativeValue { NativeValue::Readline(runtime::readline_create()) }\n");
    out.push_str(r#"
fn native_inspector_profile() -> NativeValue {
    let empty = || NativeValue::Array(runtime::array_new(Vec::new()));
    NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![
        (runtime::string("nodes"), empty()),
        (runtime::string("startTime"), NativeValue::Number(0.0)),
        (runtime::string("endTime"), NativeValue::Number(0.0)),
        (runtime::string("samples"), empty()),
        (runtime::string("timeDeltas"), empty()),
    ], hash_index: NativeHashIndex::default() }))
}
fn native_inspector_post(method: runtime::JsString, callback: NativeValue) {
    if native_value_is_function(&callback) {
        let result = if method == "Profiler.stop" {
            NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string("profile"), native_inspector_profile())], hash_index: NativeHashIndex::default() }))
        } else {
            NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }))
        };
        let _ = native_value_call(callback, vec![NativeValue::Null, result], "inspector.Session.post callback");
    }
}
fn native_inspector_session() -> NativeValue {
    NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }))
}
"#);
    let mut uses_sqlite = false;
    module.visit_expressions(&mut |value| {
        uses_sqlite |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn.starts_with("sqlite."));
    });
    if uses_sqlite {
        out.push_str(include_str!("sqlite_values_support.rs"));
    }
    // A single erased bridge covers every typed array. Checked projections
    // can then share storage without generating a cross-product of array ABIs.
    // `Object.isFrozen` / `isExtensible` on any represented array view.
    out.push_str("fn native_value_array_is_frozen(value: &NativeValue) -> Option<bool> { match value { NativeValue::Array(array) => Some(runtime::array_is_frozen(array)),\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            writeln!(
                out,
                "NativeValue::V{index}(array) => Some(runtime::array_is_frozen(array)),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    out.push_str("fn native_array_to_dynamic(value: &NativeValue) -> Option<runtime::JsArray<NativeValue>> { match value { NativeValue::Array(array) => Some(array.clone()),\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            let read = format!(
                "native_array_preserve_record({})",
                boxed(elem, "value", module)
            );
            let write = checked(elem, "native_array_restore_record(value)", module);
            writeln!(out, "NativeValue::V{index}(array) => Some(runtime::array_mapped(array.clone(), |value| {read}, |value| {write})),").unwrap();
        } else if let Type::Record { shape_id } = ty
            && module.records[*shape_id].tuple
            && specialized(ty, module)
        {
            let record = &module.records[*shape_id];
            let values = record
                .declared_order
                .iter()
                .map(|name| {
                    let field = record
                        .fields
                        .iter()
                        .find(|field| &field.name == name)
                        .expect("tuple declaration order");
                    let stored = format!(
                        "tuple.with(|tuple| tuple.{}.as_ref().expect(\"js-rust: cleared tuple\").clone())",
                        field_name(name)
                    );
                    boxed(&field.r#type, &stored, module)
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "NativeValue::V{index}(tuple) => Some(if let Some(source) = tuple.with(|tuple| tuple.source.clone()) {{ source }} else {{ let source = runtime::array_new::<NativeValue>(vec![{values}]); tuple.with_mut(|tuple| tuple.source = Some(source.clone())); source }}),").unwrap();
        }
    }
    out.push_str("_ => None } }\nfn native_array_identity(value: &NativeValue) -> Option<usize> { match value { NativeValue::Array(array) => Some(runtime::array_identity(array)),\n");
    for (index, ty) in types.iter().enumerate() {
        if let Type::Array { elem } = ty
            && **elem != Type::Dyn
        {
            writeln!(
                out,
                "NativeValue::V{index}(array) => Some(runtime::array_identity(array)),"
            )
            .unwrap();
        } else if let Type::Record { shape_id } = ty
            && module.records[*shape_id].tuple
            && specialized(ty, module)
        {
            writeln!(out, "NativeValue::V{index}(tuple) => Some(tuple.with(|tuple| tuple.source.as_ref().map(runtime::array_identity)).unwrap_or_else(|| tuple.identity())),").unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    out.push_str(r#"
fn native_object_to_string(value: NativeValue) -> NativeValue {
    if let NativeValue::Record(_, object) | NativeValue::Object(object) = &value {
        let key = runtime::PropertyKey::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag));
        let runtime::PropertyKey::Symbol(tag_key) = key else { unreachable!() };
        let custom = Some(native_object_symbol_get(object, &tag_key, value.clone()));
        if let Some(NativeValue::String(tag)) = custom {
            return NativeValue::String(runtime::string_concat(&runtime::JsString::from("[object "), &runtime::string_concat(&tag, &runtime::JsString::from("]"))));
        }
    }
"#);
    if !module.classes.is_empty() {
        out.push_str(r#"
    if matches!(&value, NativeValue::Instance(_)) {
        let custom = native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag));
        if let NativeValue::String(tag) = custom {
            return NativeValue::String(runtime::string_concat(&runtime::JsString::from("[object "), &runtime::string_concat(&tag, &runtime::JsString::from("]"))));
        }
    }
"#);
    }
    out.push_str(
        r#"
    let tag = match &value {
        NativeValue::Undefined => "Undefined",
        NativeValue::Null => "Null",
        NativeValue::Boolean(_) => "Boolean",
        NativeValue::Number(_) => "Number",
        NativeValue::BigInt(_) => "BigInt",
        NativeValue::String(_) => "String",
        NativeValue::Symbol(_) => "Symbol",
        NativeValue::Regex(_) => "RegExp",
        NativeValue::Date(_) => "Date",
        NativeValue::Promise(_) => "Promise",
        NativeValue::Map(_) => "Map",
        NativeValue::ArrayBuffer(_) => "ArrayBuffer",
        _ if native_typed_array_tag(&value).is_some() => native_typed_array_tag(&value).unwrap(),
        _ if native_value_is_function(&value) => "Function",
        _ if native_value_is_array(&value) => "Array",
        // WeakRef and FinalizationRegistry, sets and weak collections.
        _ => native_builtin_tag(&value).or_else(|| native_iterator_tag(&value)).unwrap_or("Object"),
    };
    NativeValue::String(runtime::JsString::from(format!("[object {tag}]")))
}
"#,
    );
    out.push_str("struct NativeProxy { target: Option<NativeValue>, handler: Option<NativeValue> }\nimpl runtime::Trace for NativeProxy { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { if let Some(value) = &self.target { value.trace_native(tracer); } if let Some(value) = &self.handler { value.trace_native(tracer); } } }\nimpl runtime::ClearEdges for NativeProxy { fn clear_edges(&mut self) { self.target = None; self.handler = None; } }\n");
    async_generator_definitions(&types, module, out);
    out.push_str("impl NativeTrace for NativeValue { fn trace_native(&self, tracer: &mut runtime::Tracer<'_>) { match self { Self::Wasm(v) => v.trace_native(tracer), Self::Zlib(v) => v.trace_native(tracer), Self::Callable(v) => v.trace_native(tracer), Self::Promisified(v) => v.trace_native(tracer), Self::Record(_,v) => v.trace_native(tracer), Self::Proxy(v) => v.trace_native(tracer), Self::ArrayBuffer(v) => v.trace_native(tracer), Self::WebBytesStream(v) | Self::WebBytesController(v) => v.trace_native(tracer), Self::WebBytesReader(v) => v.trace_native(tracer), Self::WebTextStream(v) => v.trace_native(tracer), Self::WebTextReader(v) => v.trace_native(tracer), Self::HttpResponse(v) | Self::FetchRequest(v) | Self::Headers(v) => v.trace_native(tracer), Self::AbortSignal(v) | Self::AbortControllerAbort(v) => v.trace_native(tracer), Self::Promise(v) | Self::PromiseResolve(v) | Self::PromiseReject(v) | Self::PromisifyCallback(v) => v.trace_native(tracer), Self::ChildMethod(v) => v.trace_native(tracer), Self::ChildStreamMethod(v, _) => v.trace_native(tracer), Self::FileWriteStreamMethod(v, _) => v.trace_native(tracer), Self::NetSocketMethod(v, _) => v.trace_native(tracer), Self::NetServerMethod(v, _) => v.trace_native(tracer), Self::DgramSocketMethod(v, _) => v.trace_native(tracer), Self::HttpClientRequestMethod(v, s, _) => { v.trace_native(tracer); s.trace_native(tracer) }, Self::HttpIncomingMethod(v, _) => v.trace_native(tracer), Self::HttpServerResponseMethod(v, _) => v.trace_native(tracer), Self::EmitterMethod(v, _) => v.trace_native(tracer), Self::StatsMethod(v, _) => v.trace_native(tracer), Self::FileHandleMethod(v, _) => v.trace_native(tracer), Self::Object(v) | Self::NullConstructor(v) | Self::BufferConstructor(v) | Self::WeakRef(v) | Self::WeakRefMethod(v) | Self::FinalizationRegistry(v) | Self::FinalizationRegistryMethod(v, _) => v.trace_native(tracer), Self::Map(v) => v.trace_native(tracer), Self::Array(v) | Self::Bound(v) => v.trace_native(tracer), Self::ArrayIterator(v) => v.trace_native(tracer), Self::MapValuesIterator(v) => v.trace_native(tracer),\n");
    if !module.classes.is_empty() {
        out.push_str("Self::Instance(v) => v.trace_native(tracer),\n");
    }
    for (i, _) in types
        .iter()
        .enumerate()
        .filter(|(_, t)| specialized(t, module))
    {
        writeln!(out, "Self::V{i}(v) => v.trace_native(tracer),").unwrap();
    }
    out.push_str("Self::BlobMethod(v, _) => v.trace_native(tracer),\n");
    out.push_str("Self::WritableMethod(v, _) => v.trace_native(tracer),\n");
    out.push_str("Self::SqliteMethod(v, _) => v.trace_native(tracer),\n");
    out.push_str("Self::Deprecated(v) => v.trace_native(tracer),\n");
    out.push_str("Self::FormData(v) => v.trace_native(tracer), Self::FormDataIterator(v, c, _) => { v.trace_native(tracer); c.trace_native(tracer); },\n");
    out.push_str("_ => {} } } }\nimpl runtime::Trace for NativeValue { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { self.trace_native(tracer); } }\nimpl runtime::ArrayElement for NativeValue { fn trace_element(&self, tracer: &mut runtime::Tracer<'_>) { self.trace_native(tracer); } }\nfn native_weak_ref_new(value: NativeValue) -> NativeValue { if matches!(&value, NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_) | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Symbol(_)) { runtime::throw_type_error(\"WeakRef target must be an object\".into()); } NativeValue::WeakRef(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"\\u{0}target\"), value)], hash_index: NativeHashIndex::default() })) }\nfn native_finalization_registry_new(callback: NativeValue) -> NativeValue { if !native_value_is_function(&callback) { runtime::throw_type_error(\"FinalizationRegistry cleanup callback must be callable\".into()); } NativeValue::FinalizationRegistry(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"callback\"), callback)], hash_index: NativeHashIndex::default() })) }\n");
    out.push_str(r#"
// FinalizationRegistry whose cleanup callbacks never run (spec-permitted;
// maintainer decision 2026-11-28): registrations stay live until unregistered,
// so `unregister(token)` reports whether a live registration used the token.
fn native_finalization_can_be_held_weakly(value: &NativeValue) -> bool {
    match value {
        NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_) | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_) => false,
        NativeValue::Symbol(symbol) => runtime::symbol_key_for(symbol).is_none(),
        _ => true,
    }
}
fn native_finalization_token_text(value: &NativeValue) -> String {
    match value {
        NativeValue::Symbol(symbol) => runtime::symbol_to_string(symbol).to_utf8_lossy().to_owned(),
        other => native_value_string(other.clone()).to_utf8_lossy().to_owned(),
    }
}
fn native_finalization_registry_call(store: runtime::Gc<NativeMap<runtime::JsString, NativeValue>>, method: u8, args: Vec<NativeValue>) -> NativeValue {
    let tokens_key = runtime::string("\u{0}unregisterTokens");
    let tokens = || store.with(|data| data.entries.iter().find(|(key, _)| *key == tokens_key).map(|(_, value)| value.clone()));
    match method {
        0 => {
            let target = args.first().cloned().unwrap_or(NativeValue::Undefined);
            let held = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            if !native_finalization_can_be_held_weakly(&target) {
                runtime::throw_type_error("FinalizationRegistry.prototype.register: invalid target".into());
            }
            if native_value_eq(&target, &held) {
                runtime::throw_type_error("FinalizationRegistry.prototype.register: target and holdings must not be same".into());
            }
            let token = args.get(2).cloned().unwrap_or(NativeValue::Undefined);
            if !matches!(token, NativeValue::Undefined) {
                if !native_finalization_can_be_held_weakly(&token) {
                    runtime::throw_type_error(format!("Invalid unregisterToken ('{}')", native_finalization_token_text(&token)));
                }
                match tokens() {
                    Some(NativeValue::Array(list)) => { runtime::array_push(&list, token); }
                    _ => store.with_mut(|data| data.entries.push((tokens_key.clone(), NativeValue::Array(runtime::array_new(vec![token]))))),
                }
            }
            NativeValue::Undefined
        }
        1 => {
            let token = args.first().cloned().unwrap_or(NativeValue::Undefined);
            if !native_finalization_can_be_held_weakly(&token) {
                runtime::throw_type_error(format!("Invalid unregisterToken ('{}')", native_finalization_token_text(&token)));
            }
            let Some(NativeValue::Array(list)) = tokens() else {
                return NativeValue::Boolean(false);
            };
            let values = runtime::array_values(&list);
            let kept = values.iter().filter(|value| !native_value_eq(value, &token)).cloned().collect::<Vec<_>>();
            let removed = kept.len() != values.len();
            if removed {
                let length = runtime::array_len(&list);
                runtime::array_splice_with_items(&list, 0.0, length, kept);
            }
            NativeValue::Boolean(removed)
        }
        _ => unreachable!("validated FinalizationRegistry method"),
    }
}

// ToPrimitive for a JavaScript function whose own `toString` shadows
// Function.prototype.toString (@protobufjs/codegen's builders).
fn native_value_own_to_string(value: &NativeValue) -> Option<runtime::JsString> {
    if !native_value_is_function(value) || !native_value_has_own(value.clone(), runtime::string("toString")) {
        return None;
    }
    let method = native_value_get(value.clone(), runtime::string("toString"));
    if !native_value_is_function(&method) {
        return None;
    }
    match native_value_call_with_this(method, value.clone(), Vec::new(), "toString") {
        primitive @ (NativeValue::Undefined | NativeValue::Null | NativeValue::Boolean(_) | NativeValue::Number(_) | NativeValue::String(_) | NativeValue::BigInt(_)) => Some(native_value_string(primitive)),
        _ => runtime::throw_type_error("Cannot convert object to primitive value".into()),
    }
}

// WHATWG FormData (Node's undici implementation): an ordered, live entry
// list of `[name, value]` pairs; values are USVStrings or Files.
fn native_form_data_brand(value: &NativeValue, brand: &str) -> bool {
    matches!(value, NativeValue::Object(object) | NativeValue::Record(_, object) if object.with(|data| data.entries.iter().any(|(key, _)| key == brand)))
}
fn native_form_data_arguments(args: &[NativeValue], required: usize, method: &str) {
    if args.len() < required {
        let noun = if required == 1 { "argument" } else { "arguments" };
        runtime::throw_type_error(format!("FormData.{method}: {required} {noun} required, but{} {} found.", if args.is_empty() { "" } else { " only" }, args.len()));
    }
}
fn native_form_data_name(value: NativeValue) -> runtime::JsString {
    runtime::string(&native_value_string(value).to_utf8_lossy())
}
fn native_form_data_entry(args: &[NativeValue], method: &str) -> NativeValue {
    let name = native_form_data_name(args[0].clone());
    let value = args[1].clone();
    let value = if native_form_data_brand(&value, "__blobBytes") {
        let type_ = native_value_get(value.clone(), runtime::string("type"));
        if args.len() >= 3 {
            let mut entries = vec![(runtime::string("type"), type_)];
            if native_form_data_brand(&value, "__fileBrand") {
                entries.push((runtime::string("lastModified"), native_value_get(value.clone(), runtime::string("lastModified"))));
            }
            let options = NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries, hash_index: NativeHashIndex::default() }));
            native_file_new(NativeValue::Array(runtime::array_new(vec![value])), NativeValue::String(native_form_data_name(args[2].clone())), options)
        } else if native_form_data_brand(&value, "__fileBrand") {
            value
        } else {
            let options = NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string("type"), type_)], hash_index: NativeHashIndex::default() }));
            native_file_new(NativeValue::Array(runtime::array_new(vec![value])), NativeValue::String(runtime::string("blob")), options)
        }
    } else if args.len() >= 3 {
        let shown = match &value {
            NativeValue::String(text) => format!("\"{}\"", text.to_utf8_lossy()),
            other => native_value_string(other.clone()).to_utf8_lossy().to_owned(),
        };
        runtime::throw_type_error(format!("FormData.{method}: Expected value (\"{shown}\") to be an instance of Blob."))
    } else {
        NativeValue::String(native_form_data_name(value))
    };
    NativeValue::Array(runtime::array_new(vec![NativeValue::String(name), value]))
}
fn native_form_data_pair(entry: &NativeValue) -> (runtime::JsString, NativeValue) {
    let NativeValue::Array(pair) = entry else { unreachable!("FormData entry pair") };
    let mut values = runtime::array_values(pair).into_iter();
    let Some(NativeValue::String(name)) = values.next() else { unreachable!("FormData entry name") };
    (name, values.next().unwrap_or(NativeValue::Undefined))
}
fn native_form_data_call(receiver: NativeValue, method: u8, args: Vec<NativeValue>) -> NativeValue {
    if method == 20 {
        let NativeValue::FormDataIterator(entries, cursor, kind) = receiver else {
            runtime::throw_type_error("'next' called on an object that does not implement interface FormData Iterator.".into())
        };
        let index = match runtime::array_values(&cursor).first() { Some(NativeValue::Number(index)) => *index as usize, _ => 0 };
        let items = runtime::array_values(&entries);
        let Some(entry) = items.get(index) else {
            return native_iterator_result(NativeValue::Undefined, true);
        };
        runtime::array_splice_with_items(&cursor, 0.0, 1.0, vec![NativeValue::Number((index + 1) as f64)]);
        let (name, value) = native_form_data_pair(entry);
        let item = match kind {
            0 => NativeValue::Array(runtime::array_new(vec![NativeValue::String(name), value])),
            1 => NativeValue::String(name),
            _ => value,
        };
        return native_iterator_result(item, false);
    }
    let NativeValue::FormData(entries) = receiver.clone() else {
        runtime::throw_type_error("Illegal invocation".into())
    };
    let items = runtime::array_values(&entries);
    let find = |name: &runtime::JsString| items.iter().filter(|entry| native_form_data_pair(entry).0 == *name).map(|entry| native_form_data_pair(entry).1).collect::<Vec<_>>();
    match method {
        0 => {
            native_form_data_arguments(&args, 2, "append");
            runtime::array_push(&entries, native_form_data_entry(&args, "append"));
            NativeValue::Undefined
        }
        1 => {
            native_form_data_arguments(&args, 2, "set");
            let entry = native_form_data_entry(&args, "set");
            let name = native_form_data_pair(&entry).0;
            let mut replaced = false;
            let mut next = Vec::with_capacity(items.len() + 1);
            for item in items.iter() {
                if native_form_data_pair(item).0 == name {
                    if !replaced {
                        next.push(entry.clone());
                        replaced = true;
                    }
                } else {
                    next.push(item.clone());
                }
            }
            if !replaced {
                next.push(entry);
            }
            { let length = runtime::array_len(&entries); runtime::array_splice_with_items(&entries, 0.0, length, next); }
            NativeValue::Undefined
        }
        2 => {
            native_form_data_arguments(&args, 1, "get");
            find(&native_form_data_name(args[0].clone())).into_iter().next().unwrap_or(NativeValue::Null)
        }
        3 => {
            native_form_data_arguments(&args, 1, "getAll");
            NativeValue::Array(runtime::array_new(find(&native_form_data_name(args[0].clone()))))
        }
        4 => {
            native_form_data_arguments(&args, 1, "has");
            NativeValue::Boolean(!find(&native_form_data_name(args[0].clone())).is_empty())
        }
        5 => {
            native_form_data_arguments(&args, 1, "delete");
            let name = native_form_data_name(args[0].clone());
            let next = items.into_iter().filter(|item| native_form_data_pair(item).0 != name).collect::<Vec<_>>();
            { let length = runtime::array_len(&entries); runtime::array_splice_with_items(&entries, 0.0, length, next); }
            NativeValue::Undefined
        }
        6 | 7 | 8 => NativeValue::FormDataIterator(entries, runtime::array_new(vec![NativeValue::Number(0.0)]), method - 6),
        9 => {
            native_form_data_arguments(&args, 1, "forEach");
            let callback = args[0].clone();
            if !native_value_is_function(&callback) {
                runtime::throw_type_error("Failed to execute 'forEach' on 'FormData': parameter 1 is not of type 'Function'.".into());
            }
            let this_arg = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            let mut index = 0;
            loop {
                let items = runtime::array_values(&entries);
                let Some(entry) = items.get(index) else { break };
                index += 1;
                let (name, value) = native_form_data_pair(entry);
                native_value_call_with_this(callback.clone(), this_arg.clone(), vec![value, NativeValue::String(name), receiver.clone()], "FormData.forEach");
            }
            NativeValue::Undefined
        }
        _ => unreachable!("validated FormData method"),
    }
}
"#);
    out.push_str(r#"
fn native_search_params_next(receiver: NativeValue) -> NativeValue {
    let NativeValue::SearchParamsIterator(params, cursor, kind) = receiver else {
        runtime::throw_type_error("Invalid URLSearchParams iterator".into())
    };
    // Read the live pair list at each step, so append and delete during a
    // for-of loop take effect without allocating a snapshot of all entries.
    let index = cursor.get() as f64;
    if index >= runtime::search_params_size(&params) {
        return native_iterator_result(NativeValue::Undefined, true);
    }
    cursor.set(cursor.get() + 1);
    let key = || NativeValue::String(runtime::search_params_key_at(&params, index));
    let value = || NativeValue::String(runtime::search_params_value_at(&params, index));
    let item = match kind {
        9 => key(),
        10 => value(),
        _ => NativeValue::Array(runtime::array_new(vec![key(), value()])),
    };
    native_iterator_result(item, false)
}
fn native_blob_new(parts: NativeValue, options: NativeValue) -> NativeValue {
    let values = match parts {
        NativeValue::Undefined => Vec::new(),
        NativeValue::Array(parts) => runtime::array_values(&parts),
        _ => runtime::throw_type_error("Blob constructor: parts must be iterable".into()),
    };
    let mut raw = Vec::new();
    for value in values {
        match value {
            NativeValue::ArrayBuffer(bytes) => raw.extend(runtime::bytes_u8_values(&bytes)),
            NativeValue::String(text) => raw.extend_from_slice(text.to_utf8_lossy().as_bytes()),
            NativeValue::Object(object) if object.with(|data| data.entries.iter().any(|(key, _)| key == "__blobBytes")) => {
                let value = object.with(|data| data.entries.iter().find(|(key, _)| key == "__blobBytes").map(|(_, value)| value.clone()).unwrap());
                if let NativeValue::ArrayBuffer(bytes) = value {
                    raw.extend(runtime::bytes_u8_values(&bytes));
                }
            }
            other => {
                if let Some(bytes) = native_value_bytes(&other) {
                    raw.extend(runtime::bytes_u8_values(&bytes));
                } else {
                    raw.extend_from_slice(native_value_string(other).to_utf8_lossy().as_bytes());
                }
            }
        }
    }
    let type_ = if matches!(options, NativeValue::Undefined | NativeValue::Null) {
        runtime::JsString::default()
    } else {
        match native_value_get(options, runtime::string("type")) {
            NativeValue::Undefined => runtime::JsString::default(),
            value => native_blob_type(value),
        }
    };
    native_blob_from_bytes(&raw, type_)
}
fn native_blob_type(value: NativeValue) -> runtime::JsString {
    if matches!(value, NativeValue::Undefined) { return runtime::empty_string(); }
    let value = native_value_string(value);
    if value.bytes().all(|byte| (32..=126).contains(&byte)) {
        runtime::string(&value.to_ascii_lowercase())
    } else {
        runtime::empty_string()
    }
}
fn native_blob_from_bytes(raw: &[u8], type_: runtime::JsString) -> NativeValue {
    let bytes = runtime::ffi_bytes_copy_in(raw);
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("__blobBytes"), NativeValue::ArrayBuffer(bytes.clone())),
            (runtime::string("size"), NativeValue::Number(raw.len() as f64)),
            (runtime::string("type"), NativeValue::String(type_)),
            (runtime::string("arrayBuffer"), NativeValue::BlobMethod(bytes.clone(), 0)),
            (runtime::string("slice"), NativeValue::BlobMethod(bytes.clone(), 2)),
            (runtime::string("text"), NativeValue::BlobMethod(bytes, 1)),
        ],
        hash_index: NativeHashIndex::default(),
    }))
}
fn native_file_new(parts: NativeValue, name: NativeValue, options: NativeValue) -> NativeValue {
    let value = native_blob_new(parts, options.clone());
    let NativeValue::Object(object) = &value else { unreachable!("Blob constructor returns an object") };
    let name = native_value_string(name);
    let last_modified = if matches!(options, NativeValue::Undefined | NativeValue::Null) {
        runtime::date_now()
    } else {
        let value = native_value_get(options, runtime::string("lastModified"));
        if matches!(value, NativeValue::Undefined) { runtime::date_now() } else { native_compare_number(&value) }
    };
    object.with_mut(|data| {
        data.entries.push((runtime::string("__fileBrand"), NativeValue::Boolean(true)));
        data.entries.push((runtime::string("name"), NativeValue::String(name)));
        data.entries.push((runtime::string("lastModified"), NativeValue::Number(last_modified)));
    });
    value
}
fn native_blob_method(bytes: runtime::JsBytes<u8>, method: u8, args: Vec<NativeValue>) -> NativeValue {
    if method == 2 {
        let raw = runtime::bytes_u8_values(&bytes);
        let size = raw.len() as f64;
        let offset = |arg: usize, default: usize| match args.get(arg) {
            None | Some(NativeValue::Undefined) => default,
            Some(value) => {
                let n = native_compare_number(value).trunc();
                if n < 0.0 { (size + n).max(0.0) as usize } else { n.clamp(0.0, size) as usize }
            }
        };
        let start = offset(0, 0);
        let end = offset(1, raw.len()).max(start);
        let type_ = native_blob_type(args.get(2).cloned().unwrap_or(NativeValue::Undefined));
        return native_blob_from_bytes(&raw[start..end], type_);
    }
    let promise = runtime::promise_new();
    let value = if method == 0 {
        NativeValue::ArrayBuffer(runtime::bytes_copy(&bytes))
    } else {
        let raw = runtime::bytes_u8_values(&bytes);
        let bytes = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&raw);
        NativeValue::String(runtime::string(&String::from_utf8_lossy(bytes)))
    };
    let _ = runtime::promise_fulfill(&promise, value);
    NativeValue::Promise(promise)
}
fn native_writable_promise(value: NativeValue) -> NativeValue {
    match value {
        NativeValue::Promise(source) => NativeValue::Promise(runtime::promise_view_map(&source, |_| NativeValue::Undefined)),
        _ => {
            let promise = runtime::promise_new();
            let _ = runtime::promise_fulfill(&promise, NativeValue::Undefined);
            NativeValue::Promise(promise)
        }
    }
}
fn native_writable_invoke(source: NativeValue, method: &str, arguments: Vec<NativeValue>) -> NativeValue {
    if matches!(source, NativeValue::Undefined | NativeValue::Null) {
        return native_writable_promise(NativeValue::Undefined);
    }
    let callback = native_value_get(source.clone(), runtime::string(method));
    if matches!(callback, NativeValue::Undefined) {
        return native_writable_promise(NativeValue::Undefined);
    }
    if !native_value_is_function(&callback) {
        runtime::throw_type_error(format!("WritableStream {method} must be callable"));
    }
    native_writable_promise(native_value_call_with_this(
        callback,
        source,
        arguments,
        "WritableStream sink callback",
    ))
}
fn native_writable_writer(source: NativeValue) -> NativeValue {
    let ready = native_writable_promise(NativeValue::Undefined);
    let closed = native_writable_promise(NativeValue::Undefined);
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("write"), NativeValue::WritableMethod(Box::new(source.clone()), 1)),
            (runtime::string("close"), NativeValue::WritableMethod(Box::new(source.clone()), 2)),
            (runtime::string("abort"), NativeValue::WritableMethod(Box::new(source), 3)),
            (runtime::string("ready"), ready),
            (runtime::string("closed"), closed),
        ],
        hash_index: NativeHashIndex::default(),
    }))
}
fn native_writable_stream_new(source: NativeValue) -> NativeValue {
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("getWriter"), NativeValue::WritableMethod(Box::new(source.clone()), 0)),
            (runtime::string("close"), NativeValue::WritableMethod(Box::new(source.clone()), 2)),
            (runtime::string("abort"), NativeValue::WritableMethod(Box::new(source), 3)),
            (runtime::string("locked"), NativeValue::Boolean(false)),
        ],
        hash_index: NativeHashIndex::default(),
    }))
}
fn native_writable_method(source: NativeValue, method: u8, arguments: Vec<NativeValue>) -> NativeValue {
    match method {
        0 => {
            if !arguments.is_empty() { runtime::throw_type_error("WritableStream.getWriter accepts no arguments".into()); }
            native_writable_writer(source)
        }
        1 => native_writable_invoke(source, "write", vec![arguments.first().cloned().unwrap_or(NativeValue::Undefined)]),
        2 => native_writable_invoke(source, "close", vec![]),
        3 => native_writable_invoke(source, "abort", vec![arguments.first().cloned().unwrap_or(NativeValue::Undefined)]),
        4..=6 => native_transform_sink(source, method, arguments),
        _ => unreachable!("validated WritableStream method"),
    }
}
"#);
    out.push_str(r#"
fn native_proxy_new(target: NativeValue, handler: NativeValue) -> NativeValue {
    for value in [&target, &handler] {
        if !matches!(value, NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::Proxy(_)) {
            runtime::throw_type_error("Cannot create proxy with a non-object as target or handler".into());
        }
    }
    NativeValue::Proxy(runtime::Gc::new(NativeProxy { target: Some(target), handler: Some(handler) }))
}
/// `Object.keys(proxy)`: without `ownKeys` or `getOwnPropertyDescriptor`
/// traps the operation forwards to the target, as in Node.
fn native_proxy_own_keys(proxy: &runtime::Gc<NativeProxy>) -> Vec<runtime::JsString> {
    let (target, handler) = proxy.with(|proxy| (
        proxy.target.as_ref().expect("js-rust: cleared Proxy target").clone(),
        proxy.handler.as_ref().expect("js-rust: cleared Proxy handler").clone(),
    ));
    for trap in ["ownKeys", "getOwnPropertyDescriptor"] {
        if !matches!(native_value_get(handler.clone(), runtime::string(trap)), NativeValue::Undefined | NativeValue::Null) {
            runtime::throw_error_code(format!("js-rust: Proxy {trap} traps are not ported for own-key reflection"), "JSR1031");
        }
    }
    native_value_own_keys(&target)
}
fn native_proxy_get(proxy: &runtime::Gc<NativeProxy>, key: NativeValue, receiver: NativeValue) -> NativeValue {
    let (target, handler) = proxy.with(|proxy| (
        proxy.target.as_ref().expect("js-rust: cleared Proxy target").clone(),
        proxy.handler.as_ref().expect("js-rust: cleared Proxy handler").clone(),
    ));
    let trap = native_value_get(handler.clone(), runtime::string("get"));
    if matches!(trap, NativeValue::Undefined | NativeValue::Null) {
        return match key {
            NativeValue::String(key) => native_value_get(target, key),
            NativeValue::Symbol(key) => native_value_symbol_get(target, key),
            other => native_value_get(target, native_value_string(other)),
        };
    }
    if !native_value_is_function(&trap) {
        runtime::throw_type_error("'get' property of a Proxy handler is not callable".into());
    }
    native_value_call_with_this(trap, handler, vec![target, key, receiver], "Proxy get trap")
}
fn native_proxy_set(proxy: &runtime::Gc<NativeProxy>, key: NativeValue, field: NativeValue, receiver: NativeValue) -> bool {
    let (target, handler) = proxy.with(|proxy| (
        proxy.target.as_ref().expect("js-rust: cleared Proxy target").clone(),
        proxy.handler.as_ref().expect("js-rust: cleared Proxy handler").clone(),
    ));
    let trap = native_value_get(handler.clone(), runtime::string("set"));
    if matches!(trap, NativeValue::Undefined | NativeValue::Null) {
        return native_reflect_set(target, key, field, receiver);
    }
    if !native_value_is_function(&trap) {
        runtime::throw_type_error("'set' property of a Proxy handler is not callable".into());
    }
    let result = native_value_call_with_this(
        trap,
        handler,
        vec![target, key, field, receiver],
        "Proxy set trap",
    );
    native_value_test(&result, "truthy")
}
fn native_reflect_has(target: NativeValue, key: NativeValue) -> bool {
    if !native_value_test(&target, "objectInstance") {
        runtime::throw_type_error("Reflect.has called on non-object".into());
    }
    let key = match key {
        key @ (NativeValue::String(_) | NativeValue::Symbol(_)) => key,
        key if native_value_test(&key, "objectInstance") =>
            runtime::throw_error_code("js-rust: Reflect.has object keys are not ported".into(), "JSR1031"),
        key => NativeValue::String(native_value_string(key)),
    };
    if let NativeValue::Proxy(proxy) = &target {
        let (inner, handler) = proxy.with(|proxy| (
            proxy.target.as_ref().expect("js-rust: cleared Proxy target").clone(),
            proxy.handler.as_ref().expect("js-rust: cleared Proxy handler").clone(),
        ));
        let trap = native_value_get(handler.clone(), runtime::string("has"));
        if matches!(trap, NativeValue::Undefined | NativeValue::Null) {
            return native_reflect_has(inner, key);
        }
        if !native_value_is_function(&trap) {
            runtime::throw_type_error("'has' property of a Proxy handler is not callable".into());
        }
        let result = native_value_call_with_this(trap, handler, vec![inner.clone(), key.clone()], "Proxy has trap");
        if native_value_test(&result, "truthy") {
            return true;
        }
        if matches!(inner, NativeValue::Proxy(_)) {
            runtime::throw_error_code("js-rust: nested Proxy descriptor traps are not ported".into(), "JSR1031");
        }
        let descriptor = native_own_property_descriptor(inner, key);
        if !matches!(descriptor, NativeValue::Undefined)
            && matches!(native_value_get(descriptor, runtime::string("configurable")), NativeValue::Boolean(false))
        {
            runtime::throw_type_error("Proxy has trap cannot hide a non-configurable property".into());
        }
        return false;
    }
    match key {
        NativeValue::Symbol(_) => native_value_has_symbol_key(target, key),
        NativeValue::String(key) => native_value_has_key(target, key),
        _ => unreachable!(),
    }
}
fn native_reflect_get(target: NativeValue, key: NativeValue, receiver: NativeValue) -> NativeValue {
    if let NativeValue::Proxy(proxy) = &target {
        return native_proxy_get(proxy, key, receiver);
    }
    match key {
        NativeValue::Symbol(key) => native_value_symbol_get(target, key),
        key => {
            let key = native_value_string(key);
            native_getter_read_with_receiver(&target, &key, &receiver)
                .unwrap_or_else(|| native_value_get(target, key))
        }
    }
}
// OrdinarySet asks a Proxy receiver for its own descriptor and then defines
// the data property. It must not call the receiver's `set` trap recursively.
fn native_reflect_proxy_receiver(mut receiver: NativeValue) -> (NativeValue, Vec<NativeValue>) {
    let mut handlers = Vec::new();
    while let NativeValue::Proxy(proxy) = &receiver {
        let (target, handler) = proxy.with(|proxy| (
            proxy.target.as_ref().expect("js-rust: cleared Proxy target").clone(),
            proxy.handler.as_ref().expect("js-rust: cleared Proxy handler").clone(),
        ));
        let trap = native_value_get(handler.clone(), runtime::string("getOwnPropertyDescriptor"));
        if !matches!(trap, NativeValue::Undefined | NativeValue::Null) {
            if !native_value_is_function(&trap) {
                runtime::throw_type_error("Proxy getOwnPropertyDescriptor trap is not callable".into());
            }
            runtime::throw_error_code("js-rust JSR1031: Proxy receiver descriptor trap is not ported".into(), "JSR1031");
        }
        handlers.push(handler);
        receiver = target;
    }
    (receiver, handlers)
}
fn native_reflect_proxy_definition(handlers: Vec<NativeValue>) {
    for handler in handlers {
        let trap = native_value_get(handler, runtime::string("defineProperty"));
        if !matches!(trap, NativeValue::Undefined | NativeValue::Null) {
            if !native_value_is_function(&trap) {
                runtime::throw_type_error("Proxy defineProperty trap is not callable".into());
            }
            runtime::throw_error_code("js-rust JSR1031: Proxy receiver defineProperty trap is not ported".into(), "JSR1031");
        }
    }
}
fn native_reflect_set(
    target: NativeValue,
    key: NativeValue,
    field: NativeValue,
    receiver: NativeValue,
) -> bool {
    if let NativeValue::Proxy(proxy) = &target {
        return native_proxy_set(proxy, key, field, receiver);
    }
    if matches!(&target, NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_)
        | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Symbol(_)) {
        runtime::throw_type_error("Reflect.set called on non-object".into());
    }
    match key {
        NativeValue::Symbol(key) => {
            if native_value_own_symbol_property(&target, &key).is_some_and(|property| !property.writable) {
                return false;
            }
            if matches!(&receiver, NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_)
                | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Symbol(_)) {
                return false;
            }
            let (receiver, handlers) = native_reflect_proxy_receiver(receiver);
            if native_value_own_symbol_property(&receiver, &key).is_some_and(|property| !property.writable) {
                return false;
            }
            if native_object_frozen(&receiver) { return false; }
            native_reflect_proxy_definition(handlers);
            if native_array_is_template_frozen(&receiver) { return false; }
            native_value_symbol_set(receiver, key, field);
        }
        key => {
            let key = native_value_string(key);
            let target_property = native_getter_lookup(&target, &key)
                .or_else(|| native_array_own_descriptor(&target, &key));
            match target_property {
                Some(runtime::OrdinaryProperty::Accessor(property)) => {
                    if matches!(property.set, NativeValue::Undefined) { return false; }
                    native_value_call_with_this(property.set, receiver, vec![field], "setter");
                    return true;
                }
                Some(runtime::OrdinaryProperty::Data(property)) if !property.writable => return false,
                _ => {}
            }
            if matches!(&receiver, NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_)
                | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Symbol(_)) {
                return false;
            }
            let (receiver, handlers) = native_reflect_proxy_receiver(receiver);
            let receiver_property = native_getter_lookup(&receiver, &key)
                .or_else(|| native_array_own_descriptor(&receiver, &key));
            match receiver_property {
                Some(runtime::OrdinaryProperty::Accessor(_)) => return false,
                Some(runtime::OrdinaryProperty::Data(property)) if !property.writable => return false,
                _ => {}
            }
            if native_object_frozen(&receiver) { return false; }
            native_reflect_proxy_definition(handlers);
            if native_array_is_template_frozen(&receiver) { return false; }
            native_value_set(receiver, key, field);
        }
    }
    true
}
"#);
    let record_tags = module
        .records
        .iter()
        .map(|record| module.record_tag(record.id))
        .collect::<Vec<_>>();
    let data_view_tags = module
        .records
        .iter()
        .filter(|record| {
            record.fields.len() == 1
                && record.fields[0].name == "\0js-rust.dataview.storage"
                && record.fields[0].r#type == Type::bytes()
        })
        .map(|record| module.record_tag(record.id).to_string())
        .collect::<Vec<_>>();
    // `new DataView(buffer, offset, length)` through a constructor value.
    let data_view_constructor = module
        .records
        .iter()
        .find(|record| data_view_tags.contains(&module.record_tag(record.id).to_string()))
        .map_or_else(
            || "runtime::throw_type_error(\"DataView storage not available\".into())".to_string(),
            |record| {
                format!(
                    "let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined); let NativeValue::ArrayBuffer(buffer) = argument(0) else {{ runtime::throw_type_error(\"First argument to DataView constructor must be an ArrayBuffer\".into()) }}; let index = |index: usize| match argument(index) {{ NativeValue::Undefined => 0.0, value => native_compare_number(&value) }}; let has_length = !matches!(argument(2), NativeValue::Undefined); let view = runtime::data_view_new(&buffer, index(1), has_length, index(2)); let view = native_bytes_value(view); NativeValue::Record({}, runtime::Gc::new(NativeRecordData {{ null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"\\0js-rust.dataview.storage\"), view)], hash_index: NativeHashIndex::default() }}))",
                    module.record_tag(record.id)
                )
            },
        );
    writeln!(
        out,
        "fn native_new_data_view(args: &[NativeValue]) -> NativeValue {{ {data_view_constructor} }}"
    )
    .unwrap();
    if data_view_tags.is_empty() {
        out.push_str("fn native_value_is_data_view(_value: &NativeValue) -> bool { false }\n");
    } else {
        writeln!(
            out,
            "fn native_value_is_data_view(value: &NativeValue) -> bool {{ matches!(value, NativeValue::Record(tag, _) if matches!(*tag, {})) }}",
            data_view_tags.join(" | ")
        )
        .unwrap();
    }
    // Values from dynamically loaded modules may enter an array literal
    // without their concrete record type appearing in another array ABI.
    let array_record_sources = module
        .records
        .iter()
        .enumerate()
        .filter_map(|(id, record)| record_storage::shared(record, module).then_some(id))
        .collect::<Vec<_>>();
    let mut view_checks = crate::ir::record_views::ViewChecks::new(&module.records, &module.unions);
    let trace_progress = std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|v| v == "1");
    let mut last_progress = std::time::Instant::now();
    let mut checked_unions = std::collections::HashSet::new();
    module.visit_expressions(&mut |expr| {
        if let Expr::DynCheck {
            r#type: Type::Union { union_id },
            ..
        } = expr
        {
            checked_unions.insert(*union_id);
        }
    });
    // Record fields are read from the shared NativeValue property store.
    // Their declared union check must therefore know every compatible record
    // tag, including a required source record viewed as `Target | undefined`.
    // Limiting this table to field ABIs avoids generating the record x union
    // cross-product for unrelated local unions in large modules.
    for record in &module.records {
        for field in &record.fields {
            if let Type::Union { union_id } = field.r#type {
                checked_unions.insert(union_id);
            }
        }
        if let Some(Type::Union { union_id }) = record.index_value.as_ref() {
            checked_unions.insert(*union_id);
        }
    }
    out.push_str("#[cold] fn native_check_failed(value: &NativeValue, id: usize, expected: &str, location: &std::panic::Location<'_>) -> ! { if std::env::var_os(\"JS_RUST_TRACE_TYPES\").is_some() { eprintln!(\"js-rust: native check {} expected {} got {:?} at {}\", id, expected, std::mem::discriminant(value), location); for frame in runtime::source_stack_frames(None, 12) { eprintln!(\"js-rust: at {frame}\"); } } runtime::throw_type_error(\"js-rust: native value does not match the required type\".into()) }\n");
    out.push_str("fn native_value_kind(value: &NativeValue) -> u16 { match value { NativeValue::String(_) => 1, NativeValue::Number(_) => 2, NativeValue::Boolean(_) => 4, NativeValue::Null => 8, NativeValue::Undefined => 16, value if native_value_is_array(value) => 32, value if native_value_is_function(value) => 64, _ => 128 } }\n");
    out.push_str("fn native_fields_fit(object: &runtime::Gc<NativeRecordData>, fields: &[(&str, u16)]) -> bool { object.with(|data| fields.iter().all(|(name, kinds)| data.entries.iter().find(|(key, _)| key == *name).map_or(16, |(_, value)| native_value_kind(value)) & kinds != 0)) }\n");
    out.push_str("fn native_box_shared_record(value: runtime::Gc<NativeRecordData>, tag: usize) -> NativeValue { native_callable_view(&value).map(|view| view.function).unwrap_or_else(|| NativeValue::Record(tag, value)) }\n");
    out.push_str("fn native_try_shared_record(value: &NativeValue, tag: usize) -> Option<runtime::Gc<NativeRecordData>> { if let NativeValue::Record(_, value) = value { Some(value.clone()) } else { native_callable_cast(value, tag) } }\n");
    out.push_str("#[track_caller] fn native_check_shared_record(value: &NativeValue, tag: usize) -> runtime::Gc<NativeRecordData> { if let NativeValue::NullConstructor(object) = value { return native_callable_attach(object.clone(), value.clone(), tag); } if let NativeValue::Object(object) = value { return object.clone(); } let location = std::panic::Location::caller(); native_try_shared_record(value, tag).unwrap_or_else(|| native_check_failed(value, tag, \"shared record\", location)) }\n");
    out.push_str("fn native_promise_property(promise: &runtime::JsPromise<NativeValue>, key: &runtime::JsString) -> NativeValue {\n");
    out.push_str("if let Some(value) = native_promise_own(promise, key) { return value; }\n");
    if types.contains(&Type::Child) {
        writeln!(out, "if key == \"child\" {{ return runtime::promise_own_get::<_, runtime::JsChild>(promise, \"child\").map(|value| {}).unwrap_or(NativeValue::Undefined); }}", boxed(&Type::Child, "value", module)).unwrap();
    }
    // `promise.then` / `promise.catch` read as function values (ids 26/27).
    out.push_str("if key == \"then\" { return NativeValue::StringMethod(26); } if key == \"catch\" { return NativeValue::StringMethod(27); } native_value_missing_kind(key, \"promise\") }\n");
    for (i, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Record { shape_id } if record_storage::shared(&module.records[*shape_id], module))
        {
            continue;
        }
        let generator_view =
            if let Some((definitions, check)) = dynamic_generator_adapter(i, ty, module) {
                out.push_str(&definitions);
                check
            } else {
                async_generator_view_check(i, ty, &types, module).unwrap_or_default()
            };
        let rt = rust_type(ty.clone(), module);
        let (box_code, try_code) = match ty {
            Type::Record { shape_id } if module.records[*shape_id].tuple => (
                format!(
                    "value.with(|tuple| tuple.source.clone()).map(NativeValue::Array).unwrap_or_else(|| NativeValue::V{i}(value))"
                ),
                format!(
                    "if let NativeValue::V{i}(v) = value {{ Some(v.clone()) }} else {{ None }}"
                ),
            ),
            Type::Record { shape_id }
                if record_storage::shared(&module.records[*shape_id], module) =>
            {
                (
                    format!(
                        "native_callable_view(&value).map(|view| view.function).unwrap_or_else(|| NativeValue::Record({}, value))",
                        record_tags[*shape_id]
                    ),
                    format!(
                        "if let NativeValue::Record(_, value) = value {{ Some(value.clone()) }} else {{ native_callable_cast(value, {}) }}",
                        record_tags[*shape_id]
                    ),
                )
            }
            Type::Promise { .. } => (
                "NativeValue::Promise(value)".into(),
                "if let NativeValue::Promise(v) = value { Some(v.clone()) } else { None }".into(),
            ),
            Type::Dyn | Type::Caught => ("value".into(), "Some(value.clone())".into()),
            Type::Undefined => (
                "{ let _ = value; NativeValue::Undefined }".into(),
                "if matches!(value, NativeValue::Undefined) { Some(()) } else { None }".into(),
            ),
            Type::Null => (
                "{ let _ = value; NativeValue::Null }".into(),
                "if matches!(value, NativeValue::Null) { Some(()) } else { None }".into(),
            ),
            Type::F64 | Type::Bigint | Type::Bool | Type::String | Type::Regex | Type::Symbol => {
                let variant = match ty {
                    Type::F64 => "Number",
                    Type::Bigint => "BigInt",
                    Type::Bool => "Boolean",
                    Type::String => "String",
                    Type::Regex => "Regex",
                    _ => "Symbol",
                };
                (
                    format!("NativeValue::{variant}(value)"),
                    format!(
                        "if let NativeValue::{variant}(v) = value {{ Some(v.clone()) }} else {{ None }}"
                    ),
                )
            }
            Type::Array { elem } if **elem == Type::Dyn => (
                "NativeValue::Array(value)".into(),
                "if let NativeValue::Array(v) = value { Some(v.clone()) } else { None }".into(),
            ),
            Type::Array { elem } => (
                // A typed view may be backed by a dynamic array containing
                // values that the view cannot represent (for example an
                // asserted-away undefined). Erasing that view must recover
                // its owner before any element conversion is attempted.
                format!(
                    "runtime::array_mapped_source::<NativeValue, {}>(&value).map(NativeValue::Array).unwrap_or_else(|| NativeValue::V{i}(value))",
                    rust_type((**elem).clone(), module)
                ),
                format!(
                    "if let NativeValue::V{i}(v) = value {{ Some(v.clone()) }} else {{ None }}"
                ),
            ),
            Type::Map { key, value } if **key == Type::Dyn && **value == Type::Dyn => (
                "NativeValue::Map(value)".into(),
                "if let NativeValue::Map(v) = value { Some(v.clone()) } else { None }".into(),
            ),
            // A typed Map view is one JavaScript Map: another view with the
            // same key representation (a JavaScript `new Map([...])` read
            // through a declared `Map<string, number>`) shares its store, and
            // this view checks each value it reads.
            Type::Map { key, value } => {
                let mut arms = vec![format!("NativeValue::V{i}(v) => Some(v.clone()),")];
                for (other, candidate) in types.iter().enumerate() {
                    if other != i
                        && matches!(candidate, Type::Map { key: other_key, value: other_value }
                            if other_key == key && !(**other_key == Type::Dyn && **other_value == Type::Dyn))
                        && specialized(candidate, module)
                    {
                        let view = super::collections::typed_map_view(
                            value,
                            "map.storage.clone()",
                            module,
                        );
                        arms.push(format!("NativeValue::V{other}(map) => Some({view}),"));
                    }
                }
                (
                    format!("NativeValue::V{i}(value)"),
                    format!("match value {{ {} _ => None }}", arms.join(" ")),
                )
            }
            Type::Classval { class_name } => {
                let class = module
                    .classes
                    .iter()
                    .position(|candidate| candidate.name == *class_name)
                    .unwrap();
                (
                    format!("NativeValue::V{i}(value)"),
                    format!(
                        "native_value_class(value).filter(|value| native_class_layout(*value) == {class})"
                    ),
                )
            }
            Type::Object { class_name } => {
                let ci = module
                    .classes
                    .iter()
                    .position(|c| c.name == *class_name)
                    .unwrap();
                (
                    "NativeValue::Instance(value)".into(),
                    format!(
                        "if let NativeValue::Instance(v) = value {{ if instance_is_{ci}(v.clone()) {{ Some(v.clone()) }} else {{ None }} }} else {{ None }}"
                    ),
                )
            }
            Type::Func { .. } => {
                let name = functions::type_name(ty, module);
                let group = types[..i]
                    .iter()
                    .filter(|candidate| matches!(candidate, Type::Func { .. }))
                    .count()
                    / CALLABLE_DISPATCH_GROUP;
                (
                    format!(
                        "{{ let properties = properties_{name}(&value); NativeValue::Callable(runtime::Gc::new(NativeCallable {{ target: Some(NativeCallableTarget::G{group}(NativeCallableTarget{group}::V{i}(value))), properties: Some(properties) }})) }}"
                    ),
                    format!(
                        "if let NativeValue::Callable(callable) = value {{ callable.with(|callable| match callable.target.as_ref()? {{ NativeCallableTarget::G{group}(NativeCallableTarget{group}::V{i}(function)) => Some(function.clone()), _ => None }}) }} else {{ None }}"
                    ),
                )
            }
            Type::Union { union_id } => {
                let arms = &module.unions[*union_id].arms;
                let b = arms
                    .iter()
                    .enumerate()
                    .map(|(tag, t)| format!("U{union_id}::V{tag}(v) => {},", boxed(t, "v", module)))
                    .collect::<String>();
                let mut c = arms.iter().enumerate().map(|(tag,t)| match t {
                    Type::Record { shape_id } if record_storage::shared(&module.records[*shape_id], module) => format!("if let NativeValue::Record(actual, object) = value {{ if *actual == {} {{ return Some(U{union_id}::V{tag}(object.clone())); }} }}", record_tags[*shape_id]),
                    _ => format!("if let Some(v) = native_try_{}(value) {{ return Some(U{union_id}::V{tag}(v)); }}", id(t,module)),
                }).collect::<String>();
                // A concrete record cannot map to a union with no record
                // arms. Skip the entire records x unions scan in that case.
                if arms.iter().any(|arm| matches!(arm, Type::Record { .. }))
                    && (checked_unions.contains(union_id)
                        || types.iter().any(
                            |array| matches!(array, Type::Array { elem } if elem.as_ref() == ty),
                        ))
                {
                    let mut mappings = std::collections::BTreeMap::new();
                    for shape_id in &array_record_sources {
                        if trace_progress && last_progress.elapsed().as_secs() >= 15 {
                            eprintln!(
                                "js-rust: checking value type {i}/{}, union {union_id}, source record {shape_id}/{}",
                                types.len(),
                                module.records.len()
                            );
                            last_progress = std::time::Instant::now();
                        }
                        let source = Type::Record {
                            shape_id: *shape_id,
                        };
                        if let Some(pairs) =
                            view_checks.pairs(&source, ty, checked_unions.contains(union_id))
                            && let Some((_, target)) = pairs.first()
                            && let Type::Record { shape_id: dest } = arms[*target]
                            && module.record_is_shared(dest)
                        {
                            mappings.entry(record_tags[*shape_id]).or_insert(*target);
                        }
                    }
                    if !mappings.is_empty() {
                        // Group source tags with the same destination arm. The
                        // checked identity-preserving conversion is unchanged,
                        // but its Rust expression is emitted only once per arm.
                        let mut targets = std::collections::BTreeMap::<usize, Vec<usize>>::new();
                        for (source, target) in mappings {
                            targets.entry(target).or_default().push(source);
                        }
                        let cases = targets
                            .into_iter()
                            .map(|(target, sources)| {
                                format!(
                                    "{} => return Some(U{union_id}::V{target}(object.clone())),",
                                    record_tag_pattern(&sources)
                                )
                            })
                            .collect::<String>();
                        c.push_str(&format!("if let NativeValue::Record(tag, object) = value {{ match *tag {{ {cases} _ => (), }} }}"));
                    }
                }
                // A single index-only dynamic record alongside unit arms has
                // an unambiguous owning view of any represented plain object.
                // Preserve exact record tags for every other union so an
                // untagged object cannot select an arbitrary structural arm.
                let record = arms.iter().enumerate().find_map(|(tag, arm)| {
                    let Type::Record { shape_id } = arm else {
                        return None;
                    };
                    let shape = &module.records[*shape_id];
                    (shape.fields.is_empty()
                        && shape.index_value == Some(Type::Dyn)
                        && record_storage::shared(shape, module)
                        && arms.iter().enumerate().all(|(i, other)| {
                            i == tag || matches!(other, Type::Null | Type::Undefined)
                        }))
                    .then_some(tag)
                });
                let view = record.map_or(String::new(), |tag| format!(
                    "if let NativeValue::Object(object) | NativeValue::Record(_, object) = value {{ return Some(U{union_id}::V{tag}(object.clone())); }}"
                ));
                (
                    format!("match value {{ {b} }}"),
                    format!("{{ {c} {view} None }}"),
                )
            }
            // Includes the storage of a `class X extends Uint8Array` instance.
            _ if *ty == Type::bytes() => (
                format!("NativeValue::V{i}(value)"),
                format!(
                    "if let NativeValue::V{i}(v) = value {{ Some(v.clone()) }} else {{ native_byte_subclass_bytes(value) }}"
                ),
            ),
            _ => (
                format!("NativeValue::V{i}(value)"),
                format!(
                    "if let NativeValue::V{i}(v) = value {{ Some(v.clone()) }} else {{ None }}"
                ),
            ),
        };
        // A direct checked record conversion is an owning property view.
        // Union tag tests still use native_try and require a known record tag;
        // an untagged object must not arbitrarily select a union's first arm.
        let object_view = if let Type::Union { union_id } = ty
            && let Some((tag, _)) = module.unions[*union_id]
                .arms
                .iter()
                .enumerate()
                .find(|(_, arm)| matches!(arm, Type::Record { shape_id } if record_storage::shared(&module.records[*shape_id], module)))
        {
            // A JS implementation can return a plain object for a declared
            // record union. Prefer a uniquely present field over the default
            // view without evaluating getters or changing the object's owner.
            // Keep native_try strict for tagged narrowing.
            let mut probes = String::new();
            let arms = &module.unions[*union_id].arms;
            let records: Vec<_> = arms
                .iter()
                .enumerate()
                .filter_map(|(index, arm)| match arm {
                    Type::Record { shape_id } => Some((index, &module.records[*shape_id])),
                    _ => None,
                })
                .collect();
            if let [(_, left), (second, right)] = records.as_slice()
                && records.iter().all(|(_, shape)| {
                    shape.index_value.is_none()
                        && !shape.tuple
                        && record_storage::shared(shape, module)
                })
            {
                let unique = |a: &crate::ir::Record, b: &crate::ir::Record| {
                    a.fields
                        .iter()
                        .filter(|f| {
                            !f.name.starts_with('\0') && !b.fields.iter().any(|g| g.name == f.name)
                        })
                        .map(|f| format!("{:?}", f.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let left_keys = unique(left, right);
                let right_keys = unique(right, left);
                if !left_keys.is_empty() && !right_keys.is_empty() {
                    probes = format!(
                        "if [{right_keys}].iter().any(|key| native_value_has_own(value.clone(), runtime::string(key))) \
                         && ![{left_keys}].iter().any(|key| native_value_has_own(value.clone(), runtime::string(key))) \
                         {{ return U{union_id}::V{second}(object.clone()); }}"
                    );
                }
            }
            // Arms that differ in what the same field holds, such as the
            // value of an iterator result, are told apart by that value.
            if probes.is_empty()
                && records.len() > 1
                && records.iter().all(|(_, shape)| {
                    shape.index_value.is_none()
                        && !shape.tuple
                        && record_storage::shared(shape, module)
                })
            {
                let fields = records
                    .iter()
                    .map(|(arm, shape)| {
                        let kinds = shape
                            .fields
                            .iter()
                            .filter(|field| !field.name.starts_with('\0'))
                            .map(|field| (field.name.as_str(), value_kinds(&field.r#type, module)))
                            .collect::<std::collections::BTreeMap<_, _>>();
                        (*arm, kinds)
                    })
                    .collect::<Vec<_>>();
                if fields.windows(2).any(|pair| pair[0].1 != pair[1].1) {
                    for (arm, kinds) in fields {
                        let kinds = kinds.into_iter().collect::<Vec<_>>();
                        probes.push_str(&format!(
                            "if native_fields_fit(object, &{kinds:?}) {{ return U{union_id}::V{arm}(object.clone()); }} "
                        ));
                    }
                }
            }
            format!(
                "if let NativeValue::Object(object) = value {{ {probes} return U{union_id}::V{tag}(object.clone()); }}"
            )
        } else if matches!(ty, Type::Record { shape_id } if module.records[*shape_id].fields.is_empty() && module.records[*shape_id].index_value == Some(Type::Dyn))
        {
            "if let NativeValue::Object(object) | NativeValue::Record(_, object) = value { return object.clone(); }".into()
        } else if matches!(ty, Type::Record { shape_id } if record_storage::shared(&module.records[*shape_id], module))
        {
            let Type::Record { shape_id } = ty else { unreachable!() };
            format!("if let NativeValue::NullConstructor(object) = value {{ return native_callable_attach(object.clone(), value.clone(), {}); }} if let NativeValue::Object(object) = value {{ return object.clone(); }}", record_tags[*shape_id])
        } else {
            String::new()
        };
        // Values that cross a Dyn boundary use the erased NativeValue::Array
        // representation.  A checked union conversion can restore the typed
        // array view when there is exactly one array arm; unlike native_try,
        // this is an owning conversion and may validate/map every element.
        // Keep ambiguous array unions strict instead of guessing an arm.
        let union_array_view = if let Type::Union { union_id } = ty {
            let arrays = module.unions[*union_id]
                .arms
                .iter()
                .enumerate()
                .filter(|(_, arm)| matches!(arm, Type::Array { .. }))
                .collect::<Vec<_>>();
            // Element categories a dynamic array element must satisfy for an
            // arm: 0 any, 1 array, 2 plain object, 3 string, 4 number.
            let category = |array: &Type| match array {
                Type::Array { elem } => match elem.as_ref() {
                    Type::Dyn => Some(0u8),
                    Type::Array { .. } => Some(1),
                    Type::Record { shape_id } if module.records[*shape_id].tuple => Some(1),
                    Type::Record { .. } => Some(2),
                    Type::String => Some(3),
                    Type::F64 => Some(4),
                    _ => None,
                },
                _ => None,
            };
            if let [(tag, array)] = arrays.as_slice() {
                let array_id = id(array, module);
                format!(
                    "if native_value_is_array(value) {{ return U{union_id}::V{tag}(native_check_{array_id}(value)); }}"
                )
            } else if arrays.len() > 1 && arrays.iter().all(|(_, array)| category(array).is_some())
            {
                // Several array views (`Row[] | any[][]`): select the first
                // arm whose element category admits every current element,
                // keeping unconstrained (`any`) element views last.
                let mut ordered = arrays.clone();
                ordered.sort_by_key(|(_, array)| category(array) == Some(0));
                let mut code = String::from(
                    "if let Some(items) = native_array_to_dynamic(value) { let length = runtime::array_len(&items) as usize; let fits = |kind: u8| (0..length).all(|index| { let element = runtime::array_get(&items, index as f64); match kind { 0 => true, 1 => native_value_is_array(&element), 2 => !native_value_is_array(&element) && matches!(element, NativeValue::Record(..) | NativeValue::Object(..)), 3 => matches!(element, NativeValue::String(_)), _ => matches!(element, NativeValue::Number(_)) } });",
                );
                for (tag, array) in ordered {
                    let array_id = id(array, module);
                    let kind = category(array).expect("checked array category");
                    code.push_str(&format!(
                        " if fits({kind}) {{ return U{union_id}::V{tag}(native_check_{array_id}(value)); }}"
                    ));
                }
                code.push_str(" }");
                code
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        // An erased array also satisfies a tuple arm of its length, through the
        // same live view a direct tuple check installs.
        let union_tuple_view = if let Type::Union { union_id } = ty {
            let tuples = module.unions[*union_id]
                .arms
                .iter()
                .enumerate()
                .filter_map(|(tag, arm)| match arm {
                    Type::Record { shape_id }
                        if module.records[*shape_id].tuple && specialized(arm, module) =>
                    {
                        Some((tag, arm, module.records[*shape_id].fields.len()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            tuples
                .iter()
                .filter(|(_, _, length)| {
                    tuples.iter().filter(|(_, _, other)| other == length).count() == 1
                })
                .map(|(tag, tuple, length)| {
                    format!(
                        "if let Some(items) = native_array_to_dynamic(value) {{ if runtime::array_len(&items) == {length}.0 {{ return U{union_id}::V{tag}(native_check_{}(value)); }} }} ",
                        id(tuple, module)
                    )
                })
                .collect::<String>()
        } else {
            String::new()
        };
        // A nullable callable may arrive through Dyn with a different native
        // signature from the checked arm. As with a direct callable check,
        // use the callable brand and install a checked forwarding ABI.
        // Object.prototype.toString and other intrinsics are callable even
        // without an allocated property store. The function check supplies
        // one for the wrapper when necessary. Only forward when there is
        // exactly one possible non-nullish arm.
        let union_function_view = if let Type::Union { union_id } = ty {
            let arms = &module.unions[*union_id].arms;
            let functions = arms
                .iter()
                .enumerate()
                .filter(|(_, arm)| matches!(arm, Type::Func { .. }))
                .collect::<Vec<_>>();
            if let [(tag, function)] = functions.as_slice()
                && arms
                    .iter()
                    .all(|arm| matches!(arm, Type::Func { .. } | Type::Null | Type::Undefined))
            {
                let function_id = id(function, module);
                format!(
                    "if native_value_is_function(value) {{ return U{union_id}::V{tag}(native_check_{function_id}(value)); }}"
                )
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let function_view = if let Type::Func { .. } = ty {
            let name = functions::type_name(ty, module);
            // A value arriving through Dyn only promises the JavaScript
            // callable brand. Its parameter and result ABI cannot be
            // inspected at runtime, so install the same checked forwarding
            // view for native intrinsics (Promise resolve/reject, bind,
            // process.write, and future callable runtime values) that we use
            // for compatible generated closures. The forwarding call still
            // boxes arguments and checks its typed result.
            // All compatible typed-function variants already pass the shared
            // brand check; repeating their lists for every target signature
            // grows generated modules quadratically.
            format!(
                "if native_value_is_function(value) {{ let properties = native_function_properties(value).unwrap_or_else(|| runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }})); return runtime::Gc::new({name}::Forward {{ original: Some(value.clone()), properties: Some(properties) }}); }}"
            )
        } else {
            String::new()
        };
        let array_view = if let Type::Array { elem } = ty {
            if **elem == Type::Dyn {
                format!(
                    "if let Some(exact) = native_try_{i}(value) {{ return exact; }} if let Some(array) = native_array_to_dynamic(value) {{ return array; }}"
                )
            } else {
                let read = checked(elem, "value", module);
                let write = boxed(elem, "value", module);
                let target = rust_type((**elem).clone(), module);
                format!(
                    "if let Some(exact) = native_try_{i}(value) {{ return exact; }} if let Some(array) = native_array_to_dynamic(value) {{ if let Some(source) = runtime::array_mapped_source::<{target}, NativeValue>(&array) {{ return source; }} return runtime::array_mapped(array, |value| {read}, |value| {write}); }}"
                )
            }
        } else {
            String::new()
        };
        let tuple_view = if let Type::Record { shape_id } = ty
            && module.records[*shape_id].tuple
            && specialized(ty, module)
        {
            let record = &module.records[*shape_id];
            let fields = record
                .fields
                .iter()
                .map(|field| format!("{}: None", field_name(&field.name)))
                .collect::<Vec<_>>()
                .join(", ");
            let keys = record
                .declared_order
                .iter()
                .map(|name| format!("{name:?}.into()"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "if let Some(source) = native_array_to_dynamic(value) {{ if runtime::array_len(&source) == {}.0 {{ return runtime::Gc::new(R{shape_id} {{ source: Some(source), own_keys: vec![{keys}], {fields} }}); }} }}",
                record.fields.len()
            )
        } else {
            String::new()
        };
        let set_view = if let Type::Set { elem } = ty {
            let read = checked(elem, "value.clone()", module);
            let write = boxed(elem, "value", module);
            format!(
                "if let Some(storage) = native_set_storage(value) {{ return NativeTypedSet {{ storage, read: |value| {read}, write: |value| {write} }}; }}"
            )
        } else {
            String::new()
        };
        writeln!(out, "fn native_box_{i}(value: {rt}) -> NativeValue {{ {box_code} }}\nfn native_try_{i}(value: &NativeValue) -> Option<{rt}> {{ {try_code} }}\n#[track_caller] fn native_check_{i}(value: &NativeValue) -> {rt} {{ {object_view} {function_view} {union_function_view} {array_view} {tuple_view} {union_tuple_view} {union_array_view} {generator_view} {set_view} let location = std::panic::Location::caller(); native_try_{i}(value).unwrap_or_else(|| native_check_failed(value, {i}, {rt:?}, location)) }}").unwrap();
    }
    out.push_str(r#"fn native_value_missing<K: runtime::JsStringSource + ?Sized>(key: &K) -> NativeValue { native_value_missing_kind(key, "object") }
fn native_value_missing_kind<K: runtime::JsStringSource + ?Sized>(key: &K, kind: &str) -> NativeValue {
    let key = key.well_formed_utf8().unwrap_or("");
    if let Some(legacy) = native_legacy_accessor_method(key) { return legacy; }
    if kind == "string" && let Some(method) = native_string_host_method(key) { return method; }
    if kind == "array" && let Some(method) = native_array_host_method(key) { return method; }
    if kind == "array" && key == "join" { return NativeValue::ArrayJoinMethod; }
    if kind == "array" && key == "splice" { return NativeValue::ArraySpliceMethod; }
    if kind == "array" && key == "toString" { return NativeValue::WebConstructor(36); }
    if kind == "array" && key == "constructor" { return NativeValue::WebConstructor(10); }
    if kind == "number" && key == "constructor" { return NativeValue::WebConstructor(NATIVE_NUMBER_CONSTRUCTOR); }
    if kind == "object" && key == "valueOf" { return NativeValue::WebConstructor(17); }
    if kind == "object" && key == "toString" { return NativeValue::ObjectToString; }
    let inherited = matches!(key, "toString" | "valueOf" | "constructor" | "__proto__" | "hasOwnProperty" | "isPrototypeOf" | "propertyIsEnumerable" | "toLocaleString");
    let specialized = match kind {
        "function" => matches!(key, "name" | "length" | "bind" | "call" | "apply" | "prototype" | "caller" | "arguments"),
        "array" => matches!(key, "map" | "filter" | "reduce" | "reduceRight" | "forEach" | "push" | "pop" | "shift" | "unshift" | "slice" | "splice" | "join" | "sort" | "reverse" | "entries" | "keys" | "values" | "includes" | "indexOf" | "at" | "find" | "findIndex" | "some" | "every" | "flat" | "flatMap" | "concat" | "with" | "toSorted" | "toReversed" | "toSpliced" | "fill" | "copyWithin" | "findLast" | "findLastIndex" | "lastIndexOf"),
        "string" => matches!(key, "trim" | "trimStart" | "trimEnd" | "split" | "replace" | "replaceAll" | "match" | "matchAll" | "search" | "slice" | "substring" | "substr" | "includes" | "startsWith" | "endsWith" | "charAt" | "charCodeAt" | "codePointAt" | "at" | "indexOf" | "lastIndexOf" | "toLowerCase" | "toUpperCase" | "repeat" | "padStart" | "padEnd" | "normalize" | "concat" | "localeCompare" | "toLocaleLowerCase" | "toLocaleUpperCase"),
        "symbol" => matches!(key, "description"),
        "regex" => matches!(key, "source" | "flags" | "lastIndex" | "global" | "ignoreCase" | "multiline" | "dotAll" | "unicode" | "unicodeSets" | "sticky" | "hasIndices" | "exec" | "test" | "compile"),
        "promise" => matches!(key, "then" | "catch" | "finally"),
        "set" => matches!(key, "add" | "has" | "delete" | "clear" | "size" | "entries" | "keys" | "values" | "forEach"),
        "map" => matches!(key, "get" | "set" | "size" | "has" | "delete" | "clear" | "entries" | "keys" | "values" | "forEach"),
        "number" => matches!(key, "toFixed" | "toExponential" | "toPrecision"),
        _ => false,
    };
    if inherited || specialized { runtime::throw_type_error(format!("js-rust: native erased {} member {} is not supported yet", kind, key)) }
    NativeValue::Undefined
}


"#);
    out.push_str("fn native_value_eq(left: &NativeValue, right: &NativeValue) -> bool { if let NativeValue::Callable(function) = left && let Some(original) = function.with(native_callable_original) { return native_value_eq(&original, right); } if let NativeValue::Callable(function) = right && let Some(original) = function.with(native_callable_original) { return native_value_eq(left, &original); } if let (Some(a), Some(b)) = (native_array_identity(left), native_array_identity(right)) { return a == b; } if let (Some(a), Some(b)) = (native_set_storage(left), native_set_storage(right)) { return a.ptr_eq(&b); } if let (Some(a), Some(b)) = (native_function_properties(left), native_function_properties(right)) { return a.ptr_eq(&b); } match (left, right) { (NativeValue::Host(a, b), NativeValue::Host(c, d)) => (a, b) == (c, d), (NativeValue::MapValuesIterator(a), NativeValue::MapValuesIterator(b)) => a.ptr_eq(b), (NativeValue::ArrayIterator(a), NativeValue::ArrayIterator(b)) => a.ptr_eq(b), (NativeValue::SyncGeneratorMethod(a), NativeValue::SyncGeneratorMethod(b)) | (NativeValue::AsyncGeneratorMethod(a), NativeValue::AsyncGeneratorMethod(b)) => a == b, (NativeValue::DateMethod(a), NativeValue::DateMethod(b)) => a == b, (NativeValue::CollectionIteratorFactory(a), NativeValue::CollectionIteratorFactory(b)) => a == b, (NativeValue::ArrayIteratorFactory, NativeValue::ArrayIteratorFactory) | (NativeValue::MapValuesNext, NativeValue::MapValuesNext) | (NativeValue::ArrayIteratorNext, NativeValue::ArrayIteratorNext) | (NativeValue::IteratorIdentity, NativeValue::IteratorIdentity) => true, (NativeValue::ArrayIndexOfMethod, NativeValue::ArrayIndexOfMethod) => true, (NativeValue::ArrayMutationMethod(a), NativeValue::ArrayMutationMethod(b)) => a == b, (NativeValue::ArrayPredicateMethod(a), NativeValue::ArrayPredicateMethod(b)) => a == b, (NativeValue::ArrayDynMethod(a), NativeValue::ArrayDynMethod(b)) => a == b, (NativeValue::RawJson(a), NativeValue::RawJson(b)) => a.ptr_eq(b), (NativeValue::Proxy(a), NativeValue::Proxy(b)) => a.ptr_eq(b), (NativeValue::Record(_,a), NativeValue::Record(_,b)) => a.ptr_eq(b), (NativeValue::Record(_,a), NativeValue::Object(b)) | (NativeValue::Object(a), NativeValue::Record(_,b)) => a.ptr_eq(b), (NativeValue::Undefined, NativeValue::Undefined) | (NativeValue::Null, NativeValue::Null) => true, (NativeValue::Number(a), NativeValue::Number(b)) => a == b, (NativeValue::BigInt(a), NativeValue::BigInt(b)) => a == b, (NativeValue::Boolean(a), NativeValue::Boolean(b)) => a == b, (NativeValue::String(a), NativeValue::String(b)) => a == b, (NativeValue::Date(a), NativeValue::Date(b)) => a == b, (NativeValue::Url(a), NativeValue::Url(b)) => std::rc::Rc::ptr_eq(a,b), (NativeValue::Symbol(a), NativeValue::Symbol(b)) => runtime::symbol_ptr_eq(a,b), (NativeValue::Regex(a), NativeValue::Regex(b)) => std::rc::Rc::ptr_eq(a,b), (NativeValue::ArrayBuffer(a), NativeValue::ArrayBuffer(b)) => runtime::array_buffer_same(a, b), (NativeValue::WebBytesStream(a), NativeValue::WebBytesStream(b)) => a.ptr_eq(b), (NativeValue::WebBytesReader(a), NativeValue::WebBytesReader(b)) => a.ptr_eq(b), (NativeValue::HttpResponse(a), NativeValue::HttpResponse(b)) | (NativeValue::FetchRequest(a), NativeValue::FetchRequest(b)) | (NativeValue::Headers(a), NativeValue::Headers(b)) => a.ptr_eq(b), (NativeValue::AbortSignal(a), NativeValue::AbortSignal(b)) | (NativeValue::AbortControllerAbort(a), NativeValue::AbortControllerAbort(b)) => a.ptr_eq(b), (NativeValue::Object(a), NativeValue::Object(b)) => a.ptr_eq(b), (NativeValue::Map(a), NativeValue::Map(b)) => a.ptr_eq(b), (NativeValue::Promise(a), NativeValue::Promise(b)) => runtime::promise_view_identity(a) == runtime::promise_view_identity(b), (NativeValue::Array(a), NativeValue::Array(b)) | (NativeValue::Bound(a), NativeValue::Bound(b)) => a.ptr_eq(b), (NativeValue::StringMethod(a), NativeValue::StringMethod(b)) | (NativeValue::ProcessWrite(a), NativeValue::ProcessWrite(b)) | (NativeValue::ProcessStdinMethod(a), NativeValue::ProcessStdinMethod(b)) | (NativeValue::PromiseStaticMethod(a), NativeValue::PromiseStaticMethod(b)) | (NativeValue::AbortSignalStatic(a), NativeValue::AbortSignalStatic(b)) => a == b, (NativeValue::ObjectConstructor, NativeValue::ObjectConstructor) | (NativeValue::ObjectIsPrototypeOf, NativeValue::ObjectIsPrototypeOf) | (NativeValue::ObjectToString, NativeValue::ObjectToString) | (NativeValue::ObjectHasOwnProperty, NativeValue::ObjectHasOwnProperty) | (NativeValue::TypedArrayToStringTag, NativeValue::TypedArrayToStringTag) | (NativeValue::ErrorPrototypeToString, NativeValue::ErrorPrototypeToString) | (NativeValue::FunctionCall, NativeValue::FunctionCall) | (NativeValue::FunctionHasInstance, NativeValue::FunctionHasInstance) | (NativeValue::Fetch, NativeValue::Fetch) | (NativeValue::AbortSignalConstructor, NativeValue::AbortSignalConstructor) | (NativeValue::BindIntrinsic, NativeValue::BindIntrinsic) | (NativeValue::ArraySpliceMethod, NativeValue::ArraySpliceMethod) | (NativeValue::ArrayMapMethod, NativeValue::ArrayMapMethod) | (NativeValue::ArrayJoinMethod, NativeValue::ArrayJoinMethod) | (NativeValue::MapConstructor, NativeValue::MapConstructor) | (NativeValue::SetConstructor, NativeValue::SetConstructor) | (NativeValue::DateConstructor, NativeValue::DateConstructor) | (NativeValue::RegexConstructor, NativeValue::RegexConstructor) | (NativeValue::LegacyUnescape, NativeValue::LegacyUnescape) | (NativeValue::PromiseConstructor, NativeValue::PromiseConstructor) => true,\n");
    out.push_str(
        "(NativeValue::InstanceSymbolMethod(a, _), NativeValue::InstanceSymbolMethod(b, _)) => a == b,\n",
    );
    out.push_str("(NativeValue::WeakRef(a), NativeValue::WeakRef(b)) | (NativeValue::FinalizationRegistry(a), NativeValue::FinalizationRegistry(b)) => a.ptr_eq(b),\n");
    out.push_str("(NativeValue::SqliteMethod(a, m), NativeValue::SqliteMethod(b, n)) => m == n && native_value_eq(a, b),\n");
    out.push_str("(NativeValue::Deprecated(a), NativeValue::Deprecated(b)) => runtime::array_ptr_eq(a, b),\n");
    out.push_str("(NativeValue::FormData(a), NativeValue::FormData(b)) | (NativeValue::FormDataIterator(a, _, _), NativeValue::FormDataIterator(b, _, _)) => runtime::array_ptr_eq(a, b),\n");
    out.push_str(
        "(NativeValue::InstanceSymbolGetter(a), NativeValue::InstanceSymbolGetter(b)) => a == b,\n",
    );
    out.push_str("(NativeValue::TimerMethod(a), NativeValue::TimerMethod(b)) => a == b,\n");
    out.push_str("(NativeValue::InstanceMethod(a, ac), NativeValue::InstanceMethod(b, bc)) => a == b && ac == bc,\n");
    out.push_str("(NativeValue::BlockList(a), NativeValue::BlockList(b)) => std::rc::Rc::ptr_eq(a, b), (NativeValue::BlockListMethod(a), NativeValue::BlockListMethod(b)) => a == b, (NativeValue::SearchParams(a), NativeValue::SearchParams(b)) => std::rc::Rc::ptr_eq(a, b), (NativeValue::SearchParamsIterator(_, a, _), NativeValue::SearchParamsIterator(_, b, _)) => std::rc::Rc::ptr_eq(a, b), (NativeValue::SearchParamsMethod(a), NativeValue::SearchParamsMethod(b)) | (NativeValue::WebConstructor(a), NativeValue::WebConstructor(b)) => a == b,\n(NativeValue::Wasm(a), NativeValue::Wasm(b)) => native_wasm_same(a, b),\n(NativeValue::Zlib(a), NativeValue::Zlib(b)) => native_zlib_same(a, b),\n(NativeValue::BufferStatic(a), NativeValue::BufferStatic(b)) => a == b,\n(NativeValue::BufferConstructor(a), NativeValue::BufferConstructor(b)) => runtime::Gc::ptr_eq(a, b),\n");
    out.push_str("(NativeValue::HttpIncomingMessageConstructor, NativeValue::HttpIncomingMessageConstructor) | (NativeValue::HttpServerResponseConstructor, NativeValue::HttpServerResponseConstructor) => true,\n");
    out.push_str("(NativeValue::DebugLog(a, _), NativeValue::DebugLog(b, _)) => a == b,\n");
    if !module.classes.is_empty() {
        out.push_str("(NativeValue::Instance(a), NativeValue::Instance(b)) => a.ptr_eq(b),\n");
    }
    for (i, t) in types
        .iter()
        .enumerate()
        .filter(|(_, t)| specialized(t, module))
    {
        let eq = match t {
            Type::Record { shape_id } if module.records[*shape_id].tuple => {
                "a.with(|a| a.source.as_ref().map(runtime::array_identity)).unwrap_or_else(|| a.identity()) == b.with(|b| b.source.as_ref().map(runtime::array_identity)).unwrap_or_else(|| b.identity())"
            }
            Type::Classval { .. } => "a == b",
            Type::Generator { r#async: false, .. } => "runtime::generator_ptr_eq(a, b)",
            Type::Generator { r#async: true, .. } => "runtime::async_generator_ptr_eq(a, b)",
            _ => "a.ptr_eq(b)",
        };
        writeln!(out, "(NativeValue::V{i}(a), NativeValue::V{i}(b)) => {eq},").unwrap();
    }
    out.push_str("_ => false } }\nfn native_value_test(value: &NativeValue, test: &str) -> bool { match test { \"constructor\" => native_value_is_constructor(value), \"bigint\" => matches!(value, NativeValue::BigInt(_)), \"number\" => matches!(value, NativeValue::Number(_)), \"boolean\" => matches!(value, NativeValue::Boolean(_)), \"string\" => matches!(value, NativeValue::String(_)), \"symbol\" => matches!(value, NativeValue::Symbol(_)), \"date\" => matches!(value, NativeValue::Date(_)), \"regex\" => matches!(value, NativeValue::Regex(_)), \"url\" => matches!(value, NativeValue::Url(_)), \"promise\" => matches!(value, NativeValue::Promise(_)), \"arrayBuffer\" => matches!(value, NativeValue::ArrayBuffer(_)), \"dataView\" => native_value_is_data_view(value), \"undefined\" => matches!(value, NativeValue::Undefined), \"null\" => matches!(value, NativeValue::Null), \"nullish\" => matches!(value, NativeValue::Undefined | NativeValue::Null), \"array\" => native_value_is_array(value), \"arrayInstance\" => native_value_is_array(value) || native_inherits_builtin(value, &NativeValue::WebConstructor(10)), \"bytes\" | \"bytes.u8\" | \"bytes.f32\" | \"bytes.f64\" | \"map\" | \"set\" => native_value_collection_brand(value, test), \"truthy\" => match value { NativeValue::Undefined | NativeValue::Null => false, NativeValue::BigInt(v) => runtime::bigint_truthy(v), NativeValue::Number(v) => *v != 0.0 && !v.is_nan(), NativeValue::Boolean(v) => *v, NativeValue::String(v) => !v.is_empty(), _ => true }, \"function\" => native_value_is_function(value),\n");
    // Native web iterables (FormData and its live iterators) run through the
    // iterator protocol in erased for-of.
    out.push_str("\"nativeIterable\" => matches!(value, NativeValue::FormData(_) | NativeValue::FormDataIterator(..) | NativeValue::SearchParams(_) | NativeValue::SearchParamsIterator(..) | NativeValue::ArrayIterator(_)),\n");
    // Any object that brings its own iterator; arrays and typed arrays are
    // read by index.
    let instance = if module.classes.is_empty() {
        ""
    } else {
        " | NativeValue::Instance(_)"
    };
    out.push_str(&format!("\"classIterable\" => matches!(value, NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::Callable(_) | NativeValue::Proxy(_){instance}) && !native_value_is_array(value) && native_value_has_symbol_key(value.clone(), NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator))),\n"));
    out.push_str("\"object\" => !matches!(value, NativeValue::Undefined | NativeValue::Null | NativeValue::BigInt(_) | NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Symbol(_)) && !native_value_test(value, \"function\"), \"syncGenerator\" => native_value_is_sync_generator(value), \"mapValuesIterator\" => matches!(value, NativeValue::MapValuesIterator(_)), \"objectInstance\" => !matches!(value, NativeValue::Undefined | NativeValue::Null | NativeValue::BigInt(_) | NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::Symbol(_)), _ => false } }\n");

    out.push_str("fn native_value_plain_record_prototype(value: &NativeValue) -> Option<bool> { match value { NativeValue::Record(_, object) | NativeValue::Object(object) => Some(object.with(|data| data.null_prototype)),\n");
    for (i, ty) in types.iter().enumerate() {
        if let Type::Record { shape_id } = ty
            && specialized(ty, module)
            && !module.records[*shape_id].tuple
        {
            writeln!(out, "NativeValue::V{i}(..) => Some(false),").unwrap();
        }
    }
    out.push_str("_ => None } }\n");
    out.push_str(include_str!("loose_equal_support.rs"));
    out.push_str(include_str!("deep_equal_support.rs"));

    out.push_str("fn native_record_plan_set(plan: NativeValue, key: runtime::JsString, value: NativeValue) { if native_getter_define_data(&plan, &key, value.clone()) { return; } match plan { NativeValue::Object(object) => object.with_mut(|data| native_record_define(&mut data.entries, key, value)), NativeValue::Record(_,object) => native_record_set(&object, key, value), _ => runtime::throw_type_error(\"js-rust: own-value plan must be a native object\".into()) } }\n");
    // Own symbol slots preserve identity; exotic receivers and inherited
    // symbol descriptors still require their own lookup contracts.
    out.push_str("fn native_value_symbol_get(value: NativeValue, key: runtime::JsSymbol) -> NativeValue { if let Some(own) = native_array_symbol_get(&value, &key) { return own; } if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)) && let Some(tag) = native_builtin_tag(&value) && !native_value_has_own_symbol_key(value.clone(), NativeValue::Symbol(key.clone())) { return NativeValue::String(runtime::string(tag)); } if matches!(&value, NativeValue::BufferConstructor(_)) && runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Species)) { return native_buffer_species(); } if native_value_is_async_generator(&value) { if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator)) { return NativeValue::IteratorIdentity; } if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)) { return NativeValue::String(runtime::string(\"AsyncGenerator\")); } return NativeValue::Undefined; } if native_value_is_sync_generator(&value) { if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) { return NativeValue::IteratorIdentity; } if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)) { return NativeValue::String(runtime::string(\"Generator\")); } return NativeValue::Undefined; } if let NativeValue::MapValuesIterator(iterator) = &value { if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) { return NativeValue::IteratorIdentity; } if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)) { return NativeValue::String(runtime::string(iterator.with(|it| native_collection_iterator_tag(it.kind)))); } return NativeValue::Undefined; } if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) { if native_value_is_array(&value) { return NativeValue::ArrayIteratorFactory; } if let Some(kind) = native_collection_kind(&value) { return NativeValue::CollectionIteratorFactory(kind); } } if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator)) && (native_value_is_array(&value) || native_collection_kind(&value).is_some()) { return NativeValue::Undefined; } if let NativeValue::Proxy(proxy) = &value { return native_proxy_get(proxy, NativeValue::Symbol(key), value.clone()); } if let NativeValue::Record(_, object) | NativeValue::Object(object) = &value { return native_object_symbol_get(object, &key, value.clone()); } match value { NativeValue::Callable(function) => function.with(|function| function.properties.as_ref().expect(\"js-rust: cleared callable properties\").with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key))).map(|property| property.value.clone()).unwrap_or(NativeValue::Undefined))), NativeValue::Record(_, object) | NativeValue::Object(object) => object.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key))).map(|property| property.value.clone()).unwrap_or(NativeValue::Undefined)), NativeValue::SearchParams(_) if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) => NativeValue::SearchParamsMethod(8), NativeValue::FormData(_) if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) => NativeValue::FormDataMethod(6), NativeValue::FormDataIterator(..) | NativeValue::SearchParamsIterator(..) if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) => NativeValue::IteratorIdentity, NativeValue::ArrayIterator(_) => if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) { NativeValue::IteratorIdentity } else if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)) { NativeValue::String(runtime::string(\"Array Iterator\")) } else { NativeValue::Undefined }, ");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => native_instance_symbol_get(object, key), ");
    }
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { .. }) {
            writeln!(out, "NativeValue::V{index}(class) => native_class_static_symbol_get(class, &key).unwrap_or(NativeValue::Undefined),").unwrap();
        }
    }
    out.push_str("NativeValue::Undefined => runtime::throw_type_error(format!(\"Cannot read properties of undefined (reading '{}')\", runtime::symbol_to_string(&key))), NativeValue::Null => runtime::throw_type_error(format!(\"Cannot read properties of null (reading '{}')\", runtime::symbol_to_string(&key))), other if native_builtin_has_symbol(&other, &key) == Some(false) => NativeValue::Undefined, _ => runtime::throw_type_error(format!(\"js-rust: symbol property access ({}) on this native value is not supported yet\", runtime::symbol_to_string(&key))) } }\n");
    if !module.classes.is_empty() {
        out.push_str("fn native_instance_symbol_get(object: runtime::Gc<NativeInstance>, key: runtime::JsSymbol) -> NativeValue { let value = object.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key.clone()))).map(|property| property.value.clone())).or_else(|| object.with(|data| native_class_brand_get(data.class, &key).then_some(NativeValue::Boolean(true)))).or_else(|| object.with(|data| native_class_symbol_get(data.class, &key))).or_else(|| native_stream_symbol(&NativeValue::Instance(object.clone()), &key)).unwrap_or(NativeValue::Undefined); match value { NativeValue::InstanceSymbolGetter(index) => native_value_call_with_this(NativeValue::InstanceSymbolGetter(index), NativeValue::Instance(object), vec![], \"symbol getter\"), other => other } }\n");
    }
    // `Array.from(value, fn)` on an erased value (graphql's valueToLiteral):
    // nullish throws, an iterable drains through the iterator protocol, and
    // any other object is read as an array-like through `length`.
    out.push_str("fn native_array_from_dynamic(value: NativeValue) -> runtime::JsArray<NativeValue> { if matches!(value, NativeValue::Undefined | NativeValue::Null) { runtime::throw_type_error(format!(\"{} is not iterable (cannot read property Symbol(Symbol.iterator))\", if matches!(value, NativeValue::Null) { \"object null\" } else { \"undefined\" })); } ");
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) && *ty != Type::bytes() {
            writeln!(out, "if let NativeValue::V{index}(items) = &value {{ return runtime::array_new((0..runtime::bytes_len_usize(items)).map(|index| NativeValue::Number(runtime::bytes_get_usize(items, index))).collect()); }}").unwrap();
        }
    }
    out.push_str("if let Some(bytes) = native_value_bytes(&value) { return runtime::array_new((0..runtime::bytes_len_usize(&bytes)).map(|index| NativeValue::Number(runtime::bytes_get_usize(&bytes, index))).collect()); } if native_value_test(&value, \"array\") { let length = match native_value_get(value.clone(), runtime::string(\"length\")) { NativeValue::Number(length) => length as usize, _ => 0 }; return runtime::array_new((0..length).map(|index| native_value_get(value.clone(), runtime::JsString::from(index.to_string()))).collect()); } if native_value_test(&value, \"string\") || native_map_entries_immediate(&value).is_some() || native_map_subclass_backing(&value).is_some() || native_set_storage(&value).is_some() || native_value_has_symbol_key(value.clone(), NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator))) { return native_value_iterable_drained(value); } let length = native_compare_number(&native_value_get(value.clone(), runtime::string(\"length\"))); let length = if length.is_nan() || length <= 0.0 { 0 } else { length.min(9007199254740991.0).floor() as usize }; runtime::array_new((0..length).map(|index| native_value_get(value.clone(), runtime::JsString::from(index.to_string()))).collect()) }\n");
    out.push_str("fn native_value_has_symbol_key(value: NativeValue, key: NativeValue) -> bool { ");
    out.push_str(
        "if matches!(&value, NativeValue::Proxy(_)) { return native_reflect_has(value, key); }\n",
    );
    out.push_str("let NativeValue::Symbol(key) = key else { runtime::throw_type_error(\"js-rust: expected a symbol key\".into()) }; if runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)) && native_builtin_tag(&value).is_some() { return true; } if native_value_is_async_generator(&value) { return runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator)) || runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)); } if native_collection_kind(&value).is_some() && runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) { return true; } if native_value_is_sync_generator(&value) || matches!(&value, NativeValue::MapValuesIterator(_) | NativeValue::ArrayIterator(_) | NativeValue::FormData(_) | NativeValue::FormDataIterator(..) | NativeValue::SearchParams(_) | NativeValue::SearchParamsIterator(..)) { return runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)) || runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)); } match value { NativeValue::Callable(function) => function.with(|function| function.properties.as_ref().expect(\"js-rust: cleared callable properties\").with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key)).is_some()))), NativeValue::Record(_, object) | NativeValue::Object(object) => object.with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key)).is_some())), ");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => object.with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key.clone())).is_some()) || native_class_brand_get(data.class, &key) || native_class_symbol_get(data.class, &key).is_some()) || native_stream_symbol(&NativeValue::Instance(object.clone()), &key).is_some(), ");
    }
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { .. }) {
            writeln!(out, "NativeValue::V{index}(class) => native_class_static_symbol_get(class, &key).is_some(),").unwrap();
        }
    }
    for (index, ty) in types.iter().enumerate() {
        let symbol = match ty {
            Type::Generator { r#async: false, .. } => "Iterator",
            Type::Generator { r#async: true, .. } => "AsyncIterator",
            _ => continue,
        };
        writeln!(
            out,
            "NativeValue::V{index}(..) => runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::{symbol})),"
        )
        .unwrap();
    }
    out.push_str("NativeValue::Date(_) => runtime::symbol_ptr_eq(&key, &runtime::symbol_well_known(runtime::WellKnownSymbol::ToPrimitive)),\n");
    out.push_str("array if native_array_symbol_get(&array, &key).is_some() => true,\n");
    out.push_str("other => native_builtin_has_symbol(&other, &key).unwrap_or_else(|| runtime::throw_error_code(\"js-rust JSR1031: symbol presence requires an ordinary object\".into(), \"JSR1031\")) } }\n");
    out.push_str("fn native_value_has_own_symbol_key(value: NativeValue, key: NativeValue) -> bool { let NativeValue::Symbol(key) = key else { runtime::throw_type_error(\"js-rust: expected a symbol key\".into()) }; match value { array if native_value_is_array(&array) => native_array_symbol_get(&array, &key).is_some(), NativeValue::Callable(function) => function.with(|function| function.properties.as_ref().expect(\"js-rust: cleared callable properties\").with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key)).is_some()))), NativeValue::Record(_, object) | NativeValue::Object(object) => object.with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key)).is_some())), ");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => object.with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key)).is_some())), ");
    }
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { .. }) {
            writeln!(out, "NativeValue::V{index}(class) => native_class_properties(class).with(|data| data.symbol_properties.as_ref().is_some_and(|table| table.get(&runtime::PropertyKey::Symbol(key)).is_some())),").unwrap();
        }
    }
    out.push_str("NativeValue::Undefined | NativeValue::Null => runtime::throw_type_error(\"Cannot convert undefined or null to object\".into()), _ => false } }\n");
    out.push_str("fn native_value_symbol_set(value: NativeValue, key: runtime::JsSymbol, field: NativeValue) { if native_value_is_array(&value) && native_array_symbol_set(&value, &key, &field) { return; } if let NativeValue::Record(_, object) | NativeValue::Object(object) = &value && native_symbol_write_meets_accessor(object, &key) { runtime::throw_error_code(\"js-rust: writes through symbol-keyed accessors are not ported\".into(), \"JSR1031\"); } let extensible = !native_object_frozen(&value); let write = |table: &mut Option<runtime::DataPropertyTable<NativeValue>>| { let table = table.get_or_insert_with(runtime::DataPropertyTable::new); let key = runtime::PropertyKey::Symbol(key); match table.write_own(&key, field.clone()) { runtime::WriteOwnDataResult::Written => (), runtime::WriteOwnDataResult::NonWritable => runtime::throw_type_error(\"Cannot assign to read only symbol property\".into()), runtime::WriteOwnDataResult::Missing => { if !extensible { runtime::throw_type_error(\"Cannot add property, object is not extensible\".into()); } let descriptor = runtime::DataDescriptor { value: Some(field), writable: Some(true), enumerable: Some(true), configurable: Some(true) }; table.define(key, &descriptor, true, NativeValue::Undefined, |_, _| false).expect(\"new symbol property\"); } } }; match value { NativeValue::Record(_, object) | NativeValue::Object(object) => object.with_mut(|data| write(&mut data.symbol_properties)), ");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => object.with_mut(|data| write(&mut data.symbol_properties)), ");
        out.push_str("class if native_value_class(&class).is_some() => native_class_static_symbols(native_value_class(&class).unwrap()).with_mut(|data| write(&mut data.symbol_properties)), ");
    }
    out.push_str("NativeValue::Callable(function) => function.with(|function| function.properties.as_ref().expect(\"js-rust: cleared callable properties\").with_mut(|data| write(&mut data.symbol_properties))), _ => runtime::throw_type_error(\"js-rust: symbol property writes require an ordinary native object\".into()) } }\n");
    out.push_str("fn native_value_symbol_define(value: NativeValue, key: runtime::JsSymbol, descriptor: runtime::DataDescriptor<NativeValue>) { let extensible = !native_object_frozen(&value); let define = |table: &mut Option<runtime::DataPropertyTable<NativeValue>>| { table.get_or_insert_with(runtime::DataPropertyTable::new).define(runtime::PropertyKey::Symbol(key), &descriptor, extensible, NativeValue::Undefined, native_value_eq).unwrap_or_else(|_| runtime::throw_type_error(\"Cannot redefine symbol property\".into())) }; match value { NativeValue::Record(_, object) | NativeValue::Object(object) => object.with_mut(|data| define(&mut data.symbol_properties)), ");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => object.with_mut(|data| define(&mut data.symbol_properties)), ");
    }
    out.push_str("NativeValue::Callable(function) => function.with(|function| function.properties.as_ref().expect(\"js-rust: cleared callable properties\").with_mut(|data| define(&mut data.symbol_properties))), _ => runtime::throw_error_code(\"js-rust JSR1031: symbol data properties require an ordinary target\".into(), \"JSR1031\") } }\n");
    out.push_str(r#"
fn native_define_ordinary_data(target: NativeValue, key: NativeValue, descriptor: NativeValue) -> NativeValue {
    // Object.defineProperty's first step: a primitive target is a TypeError.
    if matches!(&target, NativeValue::Undefined | NativeValue::Null | NativeValue::Boolean(_) | NativeValue::Number(_) | NativeValue::String(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_)) {
        runtime::throw_type_error("Object.defineProperty called on non-object".into());
    }
    if !matches!(&key, NativeValue::String(_) | NativeValue::Symbol(_)) {
        runtime::throw_error_code("js-rust JSR1031: dynamic property descriptor keys require a string or symbol".into(), "JSR1031");
    }
    let object = match descriptor {
        NativeValue::Object(object) | NativeValue::Record(_, object) => object,
        _ => runtime::throw_error_code("js-rust JSR1031: dynamic property descriptors require an ordinary descriptor".into(), "JSR1031"),
    };
    let descriptor = object.with(|data| {
        let get = |name: &str| data.entries.iter().find(|(key, _)| *key == name).map(|(_, value)| value);
        if get("get").is_some() || get("set").is_some() {
            if get("value").is_some() || get("writable").is_some() {
                runtime::throw_type_error("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute".into());
            }
            runtime::throw_error_code("js-rust JSR1031: accessor descriptor is not a data descriptor".into(), "JSR1031");
        }
        let flag = |name| match get(name) { None => None, Some(NativeValue::Boolean(value)) => Some(*value), Some(_) => runtime::throw_error_code("js-rust JSR1031: data-property flags require booleans".into(), "JSR1031") };
        runtime::DataDescriptor { value: get("value").cloned(), writable: flag("writable"), enumerable: flag("enumerable"), configurable: flag("configurable") }
    });
    match key {
        NativeValue::String(key) => {
            if !native_define_ordinary_data_descriptor(&target, &key, descriptor) {
                runtime::throw_error_code("js-rust JSR1031: string data-property target is not an ordinary object".into(), "JSR1031");
            }
        },
        NativeValue::Symbol(key) => native_value_symbol_define(target.clone(), key, descriptor),
        _ => unreachable!(),
    }
    target
}
fn native_define_ordinary_property(target: NativeValue, key: NativeValue, descriptor: NativeValue) -> NativeValue {
    let key = match key {
        NativeValue::Number(_) | NativeValue::BigInt(_) | NativeValue::Boolean(_)
        | NativeValue::Null | NativeValue::Undefined => NativeValue::String(native_value_string(key)),
        other => other,
    };
    let object = match &descriptor {
        NativeValue::Object(object) | NativeValue::Record(_, object) => object.clone(),
        _ => runtime::throw_type_error("Property description must be an object".into()),
    };
    let (get, set, value, writable, enumerable, configurable) = object.with(|data| {
        let read = |name: &str| data.entries.iter().find(|(key, _)| *key == name).map(|(_, value)| value.clone());
        (read("get"), read("set"), read("value"), read("writable"), read("enumerable"), read("configurable"))
    });
    if get.is_some() || set.is_some() {
        if value.is_some() || writable.is_some() {
            runtime::throw_type_error("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute".into());
        }
        if matches!(key, NativeValue::Symbol(_)) {
            runtime::throw_error_code("js-rust JSR1031: symbol accessor descriptors are not ported".into(), "JSR1031");
        }
        let enumerable = enumerable.unwrap_or(NativeValue::Undefined);
        let configurable = configurable.unwrap_or(NativeValue::Undefined);
        // One descriptor with both accessors is one definition: splitting it
        // would redefine a (default non-configurable) accessor and throw.
        if let (Some(getter), Some(setter)) = (get.clone(), set.clone()) {
            return native_define_ordinary_accessor(target, key, getter, setter, enumerable, configurable);
        }
        if let Some(getter) = get {
            native_define_ordinary_getter(target.clone(), key.clone(), getter, enumerable.clone(), configurable.clone());
        }
        if let Some(setter) = set {
            native_define_ordinary_setter(target.clone(), key, setter, enumerable, configurable);
        }
        return target;
    }
    native_define_ordinary_data(target, key, descriptor)
}
fn native_define_properties(target: NativeValue, descriptors: NativeValue) -> NativeValue {
    let keys = native_reflect_own_keys(descriptors.clone());
    for index in 0..runtime::array_len(&keys) as usize {
        let key = runtime::array_get(&keys, index as f64);
        let descriptor = match &key {
            NativeValue::String(key) => native_value_get(descriptors.clone(), key.clone()),
            NativeValue::Symbol(key) => native_value_symbol_get(descriptors.clone(), key.clone()),
            _ => unreachable!("Reflect.ownKeys key ABI"),
        };
        native_define_ordinary_property(target.clone(), key, descriptor);
    }
    target
}
fn native_delete_computed(value: NativeValue, key: NativeValue, strict: bool) -> bool {
    match key {
        NativeValue::Symbol(key) => match value {
            NativeValue::Object(object) | NativeValue::Record(_, object) => {
                let deleted = object.with_mut(|data| data.symbol_properties.as_mut().is_none_or(|properties| properties.delete(&runtime::PropertyKey::Symbol(key.clone()))));
                if !deleted && strict { runtime::throw_type_error(format!("Cannot delete property '{}'", runtime::symbol_to_string(&key))); }
                deleted
            }
            NativeValue::Null | NativeValue::Undefined => runtime::throw_type_error("Cannot convert undefined or null to object".into()),
            NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::String(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_) => true,
            _ => runtime::throw_error_code("js-rust JSR1031: deleting symbol properties requires an ordinary object".into(), "JSR1031"),
        },
        other => runtime::native_delete_property(&value, &native_value_string(other), strict),
    }
}
"#);
    out.push_str("fn native_copy_enumerable_symbols(target: NativeValue, source: NativeValue) { let entries = match source { NativeValue::Record(_, object) | NativeValue::Object(object) => object.with(|data| data.symbol_properties.as_ref().map(|table| table.own_keys(true).into_iter().filter_map(|key| match key { runtime::PropertyKey::Symbol(symbol) => table.get(&runtime::PropertyKey::Symbol(symbol.clone())).map(|p| (symbol, p.value.clone())), _ => None }).collect::<Vec<_>>()).unwrap_or_default()), _ => Vec::new() }; for (key, value) in entries { native_value_symbol_set(target.clone(), key, value); } }\n");
    own_key_definitions(&types, module, out);
    regex::metadata_definitions(&types, out);
    let socket_chunk = boxed(&Type::bytes(), "chunk", module);
    out.push_str(&format!(
        "fn native_dgram_chunk_value(chunk: runtime::JsBytes<u8>) -> NativeValue {{ {socket_chunk} }}
fn native_bytes_value(chunk: runtime::JsBytes<u8>) -> NativeValue {{ {socket_chunk} }}
"
    ));
    out.push_str(&format!(r#"
fn native_file_handle_call(
    handle: runtime::JsFileHandle,
    method: u8,
    args: Vec<NativeValue>,
) -> NativeValue {{
    match method {{
        0 => {{
            let buffer_value = args.first().cloned().unwrap_or(NativeValue::Undefined);
            let buffer = native_file_handle_bytes(buffer_value.clone()).unwrap_or_else(||
                runtime::throw_type_error("FileHandle.read buffer must be a Buffer or Uint8Array".into())
            );
            let offset = args.get(1).map(native_compare_number).unwrap_or(0.0);
            let length = args.get(2).map(native_compare_number).unwrap_or_else(|| runtime::bytes_len(&buffer));
            let position = args.get(3).map(native_compare_number).unwrap_or(-1.0);
            let source = runtime::file_handle_read_promise(&handle, &buffer, offset, length, position);
            NativeValue::Promise(runtime::promise_view_map(&source, move |bytes_read| {{
                NativeValue::Object(runtime::Gc::new(NativeMap {{
                    null_prototype: false,
                    symbol_properties: None,
                    entries: vec![
                        (runtime::string("bytesRead"), NativeValue::Number(bytes_read)),
                        (runtime::string("buffer"), buffer_value.clone()),
                    ],
                    hash_index: NativeHashIndex::default(),
                }}))
            }}))
        }}
        1 => {{
            let source = runtime::file_handle_close_promise(&handle);
            NativeValue::Promise(runtime::promise_view_map(&source, |_| NativeValue::Undefined))
        }}
        _ => unreachable!("validated FileHandle method"),
    }}
}}

fn native_file_handle_value(handle: runtime::JsFileHandle) -> NativeValue {{
    NativeValue::Object(runtime::Gc::new(NativeMap {{
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("read"), NativeValue::FileHandleMethod(handle.clone(), 0)),
            (runtime::string("close"), NativeValue::FileHandleMethod(handle, 1)),
        ],
        hash_index: NativeHashIndex::default(),
    }}))
}}

fn native_child_pipe(child: &runtime::JsChild, fd: usize) -> NativeValue {{
    runtime::child_pipe_value(child, fd, || match fd {{
        0 => runtime::child_stdin(child).map(native_writer_value),
        1 => runtime::child_stdout(child).map(native_child_stream_value),
        2 => runtime::child_stderr(child).map(native_child_stream_value),
        _ => unreachable!("validated stdio descriptor"),
    }}.unwrap_or(NativeValue::Null))
}}

fn native_child_stream_value(stream: runtime::JsChildStream) -> NativeValue {{
    NativeValue::Object(runtime::Gc::new(NativeMap {{
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("setEncoding"), NativeValue::ChildStreamMethod(stream.clone(), 0)),
            (runtime::string("on"), NativeValue::ChildStreamMethod(stream.clone(), 1)),
            (runtime::string("once"), NativeValue::ChildStreamMethod(stream, 2)),
        ],
        hash_index: NativeHashIndex::default(),
    }}))
}}

fn native_child_stream_call(
    stream: runtime::JsChildStream,
    method: u8,
    receiver: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {{
    if method == 0 {{
        let encoding = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string("undefined"));
        if encoding != "utf8" && encoding != "utf-8" {{
            runtime::throw_type_error("child stream encoding is not ported".into());
        }}
        runtime::child_stream_set_encoding_utf8(&stream);
        return receiver;
    }}
    let event = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string("undefined"));
    let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {{
        runtime::throw_type_error("child stream listener must be a function".into());
    }}
    let traced = callback.clone();
    let trace: std::rc::Rc<dyn for<'a> Fn(&mut runtime::Tracer<'a>)> =
        std::rc::Rc::new(move |tracer| traced.trace_native(tracer));
    match event.well_formed_utf8().unwrap_or("") {{
        "data" => {{
            let encoded = runtime::child_stream_encoding_utf8(&stream);
            runtime::child_stream_on_data(
                &stream,
                std::rc::Rc::new(move |chunk| {{
                    let value = if encoded {{
                        NativeValue::String(runtime::bytes_to_string(&chunk, &runtime::string("utf8")))
                    }} else {{
                        {socket_chunk}
                    }};
                    let _ = native_value_call(callback.clone(), vec![value], "child stream data listener");
                }}),
                trace,
                method == 2,
            );
        }}
        "end" => {{
            runtime::child_stream_on_end(
                &stream,
                std::rc::Rc::new(move || {{
                    let _ = native_value_call(callback.clone(), Vec::new(), "child stream end listener");
                }}),
                trace,
            );
        }}
        "error" => {{
            runtime::child_stream_on_error(
                &stream,
                std::rc::Rc::new(move |error| {{
                    let _ = native_value_call(callback.clone(), vec![native_caught(runtime::caught_value(error))], "child stream error listener");
                }}),
                trace,
            );
        }}
        _ => runtime::throw_type_error("child stream event is not ported".into()),
    }}
    receiver
}}

fn native_net_socket_value(socket: runtime::JsNetSocket) -> NativeValue {{
    let mut entries = vec![
        (runtime::string("on"), NativeValue::NetSocketMethod(socket.clone(), 0)),
        (runtime::string("once"), NativeValue::NetSocketMethod(socket.clone(), 1)),
        (runtime::string("write"), NativeValue::NetSocketMethod(socket.clone(), 2)),
        (runtime::string("destroy"), NativeValue::NetSocketMethod(socket.clone(), 3)),
        (runtime::string("end"), NativeValue::NetSocketMethod(socket.clone(), 4)),
        (runtime::string("connect"), NativeValue::NetSocketMethod(socket.clone(), 5)),
        (runtime::string("setTimeout"), NativeValue::NetSocketMethod(socket.clone(), 6)),
    ];
    if runtime::tls_socket_encrypted(&socket).is_some() {{
        entries.push((runtime::string("getProtocol"), NativeValue::NetSocketMethod(socket.clone(), 7)));
        entries.push((runtime::string("getCipher"), NativeValue::NetSocketMethod(socket.clone(), 8)));
        entries.push((runtime::string("getPeerCertificate"), NativeValue::NetSocketMethod(socket, 9)));
    }}
    NativeValue::Object(runtime::Gc::new(NativeMap {{
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }}))
}}

fn native_tls_certificate_name(fields: Vec<(runtime::JsString, Vec<runtime::JsString>)>) -> NativeValue {{
    let entries = fields.into_iter().map(|(key, values)| {{
        let value = if values.len() == 1 {{
            NativeValue::String(values.into_iter().next().expect("one name value"))
        }} else {{
            NativeValue::Array(runtime::array_new(values.into_iter().map(NativeValue::String).collect()))
        }};
        (key, value)
    }}).collect();
    NativeValue::Object(runtime::Gc::new(NativeMap {{
        null_prototype: true,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }}))
}}

fn native_tls_peer_certificate(socket: &runtime::JsNetSocket) -> NativeValue {{
    let certificate = match runtime::tls_socket_peer_certificate(socket) {{
        None => return NativeValue::Null,
        Some(None) => return NativeValue::Object(runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }})),
        Some(Some(value)) => value,
    }};
    let entries = vec![
        (runtime::string("subject"), native_tls_certificate_name(certificate.subject)),
        (runtime::string("issuer"), native_tls_certificate_name(certificate.issuer)),
        (runtime::string("ca"), NativeValue::Boolean(certificate.ca)),
        (runtime::string("valid_from"), NativeValue::String(certificate.valid_from)),
        (runtime::string("valid_to"), NativeValue::String(certificate.valid_to)),
        (runtime::string("fingerprint"), NativeValue::String(certificate.fingerprint)),
        (runtime::string("fingerprint256"), NativeValue::String(certificate.fingerprint256)),
        (runtime::string("fingerprint512"), NativeValue::String(certificate.fingerprint512)),
        (runtime::string("serialNumber"), NativeValue::String(certificate.serial_number)),
    ];
    NativeValue::Object(runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries, hash_index: NativeHashIndex::default() }}))
}}

fn native_tls_connect_options(options: NativeValue, callback: NativeValue) -> NativeValue {{
    // Unported options are reported before the host/port contract: a socket
    // wrapper (`{{ socket, servername }}`) has no host of its own.
    for key in native_value_own_keys(&options) {{
        let known = matches!(key.well_formed_utf8(), Some("host" | "port" | "servername" | "rejectUnauthorized" | "ca" | "timeout"));
        if !known && !matches!(native_value_get(options.clone(), key.clone()), NativeValue::Undefined) {{
            runtime::throw_error_code(format!("js-rust: tls.connect option '{{}}' is not ported", key), "JSR1031");
        }}
    }}
    let host = match native_value_get(options.clone(), runtime::string("host")) {{
        NativeValue::String(value) => value,
        _ => runtime::throw_type_error("js-rust: tls.connect host must be a string".into()),
    }};
    let port = match native_value_get(options.clone(), runtime::string("port")) {{
        NativeValue::Number(value) => value,
        _ => runtime::throw_type_error("js-rust: tls.connect port must be a number".into()),
    }};
    // Node defaults the SNI name to the host; an IP host sends no SNI, which
    // the runtime derives from an IP-address server name.
    let servername = match native_value_get(options.clone(), runtime::string("servername")) {{
        NativeValue::String(value) => value,
        NativeValue::Undefined => host.clone(),
        _ => runtime::throw_type_error("js-rust: tls.connect servername must be a string".into()),
    }};
    let timeout = match native_value_get(options.clone(), runtime::string("timeout")) {{
        NativeValue::Undefined => None,
        NativeValue::Number(value) => Some(value),
        _ => runtime::throw_type_error("The \"timeout\" argument must be of type number".into()),
    }};
    let reject_unauthorized = match native_value_get(options.clone(), runtime::string("rejectUnauthorized")) {{
        NativeValue::Undefined => true,
        NativeValue::Boolean(value) => value,
        _ => runtime::throw_error_code("js-rust: tls.connect rejectUnauthorized must be boolean".into(), "JSR1031"),
    }};
    let ca = match native_value_get(options, runtime::string("ca")) {{
        NativeValue::Undefined => None,
        NativeValue::String(value) => Some(value),
        _ => runtime::throw_error_code("js-rust: tls.connect ca must be a PEM string".into(), "JSR1031"),
    }};
    if !matches!(callback, NativeValue::Undefined) && !native_value_is_function(&callback) {{
        runtime::throw_type_error("The callback argument must be of type function".into());
    }}
    let socket = runtime::tls_socket_connect(port, &host, &servername, reject_unauthorized, ca);
    let value = native_net_socket_value(socket.clone());
    if let Some(timeout) = timeout {{
        let _ = native_net_socket_call(socket.clone(), 6, value.clone(), vec![NativeValue::Number(timeout)]);
    }}
    if !matches!(callback, NativeValue::Undefined) {{
        let _ = native_net_socket_call(socket, 1, value.clone(), vec![NativeValue::String(runtime::string("secureConnect")), callback]);
    }}
    value
}}

fn native_net_socket_property(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {{
    let NativeValue::Object(object) = value else {{ return None }};
    // Inspect the receiver only when this property could be socket state.
    let socket = || object.with(|data| data.entries.iter().find_map(|(_, value)| match value {{
        NativeValue::NetSocketMethod(socket, _) => Some(socket.clone()),
        _ => None,
    }}));
    match key.well_formed_utf8()? {{
        "destroyed" => Some(NativeValue::Boolean(runtime::net_socket_destroyed(&socket()?))),
        "connecting" => Some(NativeValue::Boolean(runtime::net_socket_connecting(&socket()?))),
        "readable" => Some(NativeValue::Boolean(runtime::net_socket_readable(&socket()?))),
        "writable" => Some(NativeValue::Boolean(runtime::net_socket_writable(&socket()?))),
        "timeout" => Some(runtime::net_socket_timeout(&socket()?).map(NativeValue::Number).unwrap_or(NativeValue::Undefined)),
        "bytesWritten" => Some(NativeValue::Number(runtime::net_socket_bytes_written(&socket()?))),
        "remoteAddress" => Some(runtime::net_socket_remote_address(&socket()?).map(NativeValue::String).unwrap_or(NativeValue::Undefined)),
        "authorized" if runtime::tls_socket_encrypted(&socket()?).is_some() => Some(NativeValue::Boolean(runtime::tls_socket_authorized(&socket()?))),
        "authorizationError" if runtime::tls_socket_encrypted(&socket()?).is_some() => Some(runtime::tls_socket_authorization_error(&socket()?).map(NativeValue::String).unwrap_or(NativeValue::Null)),
        "encrypted" => runtime::tls_socket_encrypted(&socket()?).map(NativeValue::Boolean),
        _ => None,
    }}
}}

fn native_net_server_value(server: runtime::JsNetServer) -> NativeValue {{
    NativeValue::Object(runtime::Gc::new(NativeMap {{
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("on"), NativeValue::NetServerMethod(server.clone(), 0)),
            (runtime::string("once"), NativeValue::NetServerMethod(server.clone(), 1)),
            (runtime::string("off"), NativeValue::NetServerMethod(server.clone(), 2)),
            (runtime::string("listen"), NativeValue::NetServerMethod(server.clone(), 3)),
            (runtime::string("close"), NativeValue::NetServerMethod(server, 4)),
        ],
        hash_index: NativeHashIndex::default(),
    }}))
}}

fn native_net_server_listener(
    server: &runtime::JsNetServer,
    event: &runtime::JsString,
    callback: NativeValue,
    once: bool,
) {{
    if !native_value_is_function(&callback) {{
        runtime::throw_type_error("The listener argument must be of type function".into());
    }}
    let traced = callback.clone();
    let trace: std::rc::Rc<dyn for<'a> Fn(&mut runtime::Tracer<'a>)> =
        std::rc::Rc::new(move |tracer| traced.trace_native(tracer));
    match event.well_formed_utf8().unwrap_or("") {{
        "connection" => {{
            let target = callback;
            runtime::net_server_on_connection(
                server,
                std::rc::Rc::new(move |socket| {{
                    let _ = native_value_call(
                        target.clone(),
                        vec![native_net_socket_value(socket)],
                        "net.Server connection listener",
                    );
                }}),
                trace,
                once,
            );
        }}
        "request" => native_http_server_on_request(server, callback, trace, once),
        "listening" => {{
            let target = callback;
            runtime::net_server_on_listening(
                server,
                std::rc::Rc::new(move || {{
                    let _ = native_value_call(target.clone(), Vec::new(), "net.Server listening listener");
                }}),
                trace,
                once,
            );
        }}
        "close" => {{
            let target = callback;
            runtime::net_server_on_close(
                server,
                std::rc::Rc::new(move || {{
                    let _ = native_value_call(target.clone(), Vec::new(), "net.Server close listener");
                }}),
                trace,
                once,
            );
        }}
        "error" => {{
            let target = callback;
            runtime::net_server_on_error(
                server,
                std::rc::Rc::new(move |error| {{
                    let value = native_caught(runtime::caught_value(error));
                    let _ = native_value_call(target.clone(), vec![value], "net.Server error listener");
                }}),
                trace,
                once,
            );
        }}
        _ => runtime::throw_error_code(
            format!("js-rust: net.Server event '{{}}' is not ported", event),
            "JSR1031",
        ),
    }}
}}

fn native_net_server_call(
    server: runtime::JsNetServer,
    method: u8,
    receiver: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {{
    match method {{
        0 | 1 => {{
            let event = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string("undefined"));
            let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            native_net_server_listener(&server, &event, callback, method == 1);
        }}
        2 => {{
            let event = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string("undefined"));
            if event == "error" {{
                runtime::net_server_off_error(&server);
            }} else {{
                runtime::throw_error_code(
                    format!("js-rust: net.Server.off('{{}}') is not ported", event),
                    "JSR1031",
                );
            }}
        }}
        3 => {{
            let path = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string("undefined"));
            if let Some(callback) = args.get(1).cloned().filter(native_value_is_function) {{
                native_net_server_listener(&server, &runtime::string("listening"), callback, true);
            }}
            runtime::net_server_listen_path(&server, &path);
        }}
        4 => {{
            if let Some(callback) = args.first().cloned().filter(native_value_is_function) {{
                native_net_server_listener(&server, &runtime::string("close"), callback, true);
            }}
            runtime::net_server_close(&server);
        }}
        5 => return native_http_server_address(&server),
        6 => native_http_server_listen(&server, &args),
        _ => unreachable!("validated net.Server method"),
    }}
    receiver
}}

fn native_bun_connect(
    host: runtime::JsString,
    port: f64,
    open: NativeValue,
    data: NativeValue,
    close: NativeValue,
    error: NativeValue,
    connect_error: NativeValue,
) -> runtime::JsPromise<NativeValue> {{
    let promise = runtime::promise_new();
    let socket = runtime::net_socket_connect_deferred(port, &host);
    let value = native_net_socket_value(socket.clone());
    let connected = std::rc::Rc::new(std::cell::Cell::new(false));

    let connect_value = value.clone();
    let connect_open = open.clone();
    let connect_promise = promise.clone();
    let connect_state = connected.clone();
    let connect_trace = NativeValue::Array(runtime::array_new(vec![
        open,
        value.clone(),
        NativeValue::Promise(promise.clone()),
    ]));
    runtime::net_socket_on_connect(
        &socket,
        std::rc::Rc::new(move || {{
            connect_state.set(true);
            if native_value_is_function(&connect_open) {{
                let _ = native_value_call(
                    connect_open.clone(),
                    vec![connect_value.clone()],
                    "Bun.connect open handler",
                );
            }}
            let _ = runtime::promise_fulfill(&connect_promise, connect_value.clone());
        }}),
        std::rc::Rc::new(move |tracer| connect_trace.trace_native(tracer)),
        true,
    );

    if native_value_is_function(&data) {{
        let data_value = value.clone();
        let data_callback = data.clone();
        let data_trace = NativeValue::Array(runtime::array_new(vec![data, value.clone()]));
        runtime::net_socket_on_data(
            &socket,
            std::rc::Rc::new(move |chunk, _| {{
                let _ = native_value_call(
                    data_callback.clone(),
                    vec![data_value.clone(), NativeValue::ArrayBuffer(chunk)],
                    "Bun.connect data handler",
                );
            }}),
            std::rc::Rc::new(move |tracer| data_trace.trace_native(tracer)),
            false,
        );
    }}
    if native_value_is_function(&close) {{
        let close_value = value.clone();
        let close_callback = close.clone();
        let close_trace = NativeValue::Array(runtime::array_new(vec![close, value.clone()]));
        runtime::net_socket_on_close(
            &socket,
            std::rc::Rc::new(move || {{
                let _ = native_value_call(
                    close_callback.clone(),
                    vec![close_value.clone()],
                    "Bun.connect close handler",
                );
            }}),
            std::rc::Rc::new(move |tracer| close_trace.trace_native(tracer)),
            false,
        );
    }}

    let error_value = value.clone();
    let error_promise = promise.clone();
    let error_state = connected;
    let error_callback = error.clone();
    let connect_error_callback = connect_error.clone();
    let error_trace = NativeValue::Array(runtime::array_new(vec![
        error,
        connect_error,
        value,
        NativeValue::Promise(promise.clone()),
    ]));
    runtime::net_socket_on_error(
        &socket,
        std::rc::Rc::new(move |failure| {{
            let reason = runtime::caught_value(failure.clone());
            let callback = if error_state.get() {{
                error_callback.clone()
            }} else {{
                connect_error_callback.clone()
            }};
            if native_value_is_function(&callback) {{
                let _ = native_value_call(
                    callback,
                    vec![error_value.clone(), native_caught(reason.clone())],
                    "Bun.connect error handler",
                );
            }}
            let _ = runtime::promise_reject(&error_promise, reason);
        }}),
        std::rc::Rc::new(move |tracer| error_trace.trace_native(tracer)),
        false,
    );
    runtime::net_socket_start_connect(&socket);
    promise
}}

fn native_net_socket_call(socket: runtime::JsNetSocket, method: u8, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {{
    let owns_socket = match &receiver {{
        NativeValue::Object(object) => object.with(|data| data.entries.iter().any(|(_, value)| matches!(value, NativeValue::NetSocketMethod(candidate, _) if candidate.ptr_eq(&socket)))),
        _ => false,
    }};
    if !owns_socket {{ runtime::throw_error_code("js-rust: borrowed or detached socket methods are not supported yet".into(), "JSR1031"); }}
    match method {{
        7 => runtime::tls_socket_protocol(&socket).map(NativeValue::String).unwrap_or(NativeValue::Null),
        8 => match runtime::tls_socket_cipher(&socket) {{
            None => NativeValue::Null,
            Some(None) => NativeValue::Undefined,
            Some(Some(cipher)) => NativeValue::Object(runtime::Gc::new(NativeMap {{
                null_prototype: false,
                symbol_properties: None,
                entries: vec![
                    (runtime::string("name"), NativeValue::String(cipher.name)),
                    (runtime::string("standardName"), NativeValue::String(cipher.standard_name)),
                    (runtime::string("version"), NativeValue::String(cipher.version)),
                ],
                hash_index: NativeHashIndex::default(),
            }})),
        }},
        9 => {{
            if args.first().is_some_and(|value| !matches!(value, NativeValue::Undefined | NativeValue::Boolean(false))) {{
                runtime::throw_error_code("js-rust: detailed TLS certificate chains are not ported".into(), "JSR1031");
            }}
            native_tls_peer_certificate(&socket)
        }},
        0 | 1 => {{
            let event = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string("undefined"));
            let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            if !native_value_is_function(&callback) {{
                runtime::throw_type_error("The listener argument must be of type function".into());
            }}
            let once = method == 1;
            match event.well_formed_utf8().unwrap_or("") {{
                "connect" => {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::net_socket_on_connect(&socket, std::rc::Rc::new(move || {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![], "socket connect listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                "secureConnect" => {{
                    if runtime::tls_socket_encrypted(&socket).is_none() {{ runtime::throw_error_code("js-rust: secureConnect requires a TLS socket".into(), "JSR1031"); }}
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::tls_socket_on_secure_connect(&socket, std::rc::Rc::new(move || {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![], "TLS secureConnect listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                "timeout" => {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::net_socket_on_timeout(&socket, std::rc::Rc::new(move || {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![], "socket timeout listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                "data" => {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::net_socket_on_data(&socket, std::rc::Rc::new(move |chunk, _| {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![{socket_chunk}], "socket data listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                "end" => {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::net_socket_on_end(&socket, std::rc::Rc::new(move || {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![], "socket end listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                "close" => {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let closed_socket = socket.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::net_socket_on_close(&socket, std::rc::Rc::new(move || {{ let had_error = runtime::net_socket_had_error(&closed_socket); let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![NativeValue::Boolean(had_error)], "socket close listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                "error" => {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback.clone(), receiver.clone()]));
                    runtime::net_socket_on_error(&socket, std::rc::Rc::new(move |error| {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![native_caught(runtime::caught_value(error))], "socket error listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), once);
                }}
                name => runtime::throw_type_error(format!("js-rust: socket event '{{name}}' is not supported")),
            }}
            receiver
        }}
        2 => {{
            match args.first().cloned().unwrap_or(NativeValue::Undefined) {{
                NativeValue::String(value) => runtime::net_socket_write_str(&socket, &value),
                NativeValue::ArrayBuffer(value) => runtime::net_socket_write_bytes(&socket, &value),
                _ => runtime::throw_type_error("socket.write chunk must be a string or byte buffer".into()),
            }}
            NativeValue::Boolean(true)
        }}
        3 => {{ if args.first().is_some_and(|value| !matches!(value, NativeValue::Undefined | NativeValue::Null)) {{ runtime::throw_error_code("js-rust: socket.destroy(error) is not supported yet".into(), "JSR1031"); }} runtime::net_socket_destroy(&socket); receiver }}
        4 => {{
            match args.first().cloned() {{
                Some(NativeValue::String(value)) => runtime::net_socket_end_str(&socket, &value),
                Some(NativeValue::ArrayBuffer(value)) => runtime::net_socket_end_bytes(&socket, &value),
                Some(NativeValue::Undefined) | None => runtime::net_socket_end(&socket),
                _ => runtime::throw_type_error("socket.end chunk must be a string or byte buffer".into()),
            }}
            receiver
        }}
        5 => {{
            if args.is_empty() || args.len() > 3 {{ runtime::throw_error_code("js-rust: unsupported socket.connect arguments".into(), "JSR1031"); }}
            let port = match &args[0] {{ NativeValue::Number(port) => *port, NativeValue::String(_) => native_compare_number(&args[0]), _ => runtime::throw_type_error_code("The port argument must be a number or string".into(), "ERR_INVALID_ARG_TYPE") }};
            let (host, callback) = match args.get(1) {{
                None | Some(NativeValue::Undefined) => (runtime::string("localhost"), args.get(2).cloned()),
                Some(NativeValue::String(host)) => (host.clone(), args.get(2).cloned()),
                Some(value) if native_value_is_function(value) => (runtime::string("localhost"), Some(value.clone())),
                _ => runtime::throw_error_code("js-rust: unsupported socket.connect host".into(), "JSR1031"),
            }};
            if let Some(callback) = callback.filter(|value| !matches!(value, NativeValue::Undefined)) {{
                if !native_value_is_function(&callback) {{ runtime::throw_type_error_code("The listener argument must be of type function".into(), "ERR_INVALID_ARG_TYPE"); }}
                let invoke = callback.clone();
                let this = receiver.clone();
                let traced = NativeValue::Array(runtime::array_new(vec![callback, receiver.clone()]));
                runtime::net_socket_on_connect(&socket, std::rc::Rc::new(move || {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![], "socket connect listener"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), true);
            }}
            let _ = runtime::net_socket_connect_existing(&socket, port, &host);
            receiver
        }}
        6 => {{
            if args.is_empty() || args.len() > 2 {{ runtime::throw_error_code("js-rust: unsupported socket.setTimeout arguments".into(), "JSR1031"); }}
            let NativeValue::Number(delay) = args[0] else {{ runtime::throw_type_error_code("The msecs argument must be of type number".into(), "ERR_INVALID_ARG_TYPE") }};
            runtime::net_socket_validate_timeout(delay);
            let callback = args.get(1).cloned().filter(|value| !matches!(value, NativeValue::Undefined));
            if callback.as_ref().is_some_and(|value| !native_value_is_function(value)) {{ runtime::throw_type_error_code("The callback argument must be of type function".into(), "ERR_INVALID_ARG_TYPE"); }}
            if delay == 0.0 && callback.is_some() {{ runtime::throw_error_code("js-rust: disabling a socket timeout with a callback is not supported yet".into(), "JSR1031"); }}
            let _ = runtime::net_socket_set_timeout(&socket, delay);
            if delay > 0.0 {{
                if let Some(callback) = callback {{
                    let invoke = callback.clone();
                    let this = receiver.clone();
                    let traced = NativeValue::Array(runtime::array_new(vec![callback, receiver.clone()]));
                    runtime::net_socket_on_timeout(&socket, std::rc::Rc::new(move || {{ let _ = native_value_call_with_this(invoke.clone(), this.clone(), vec![], "socket timeout callback"); }}), std::rc::Rc::new(move |tracer| traced.trace_native(tracer)), true);
                }}
            }}
            receiver
        }}
        _ => unreachable!("validated socket method"),
    }}
}}
"#));
    out.push_str(include_str!("file_write_stream_support.rs"));
    let mut helpers = String::new();
    out.push_str(r#"
thread_local! { static NATIVE_JSON: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) }; }
fn native_json_value() -> NativeValue {
    NATIVE_JSON.with(|slot| slot.borrow_mut().get_or_insert_with(|| {
        let obj = native_ordinary_object_construct(vec![]);
        for (key, op) in [("parse",31),("stringify",32),("rawJSON",33),("isRawJSON",34)] {
            native_define_ordinary_data_descriptor(&obj, &runtime::string(key), runtime::DataDescriptor {
                value: Some(NativeValue::WebConstructor(op)), writable: Some(true), enumerable: Some(false), configurable: Some(true)
            });
        }
        obj
    }).clone())
}
fn native_symbol_static(key: &runtime::JsString) -> NativeValue {
    match key.to_utf8_lossy() {
        "name" => NativeValue::String("Symbol".into()),
        "length" => NativeValue::Number(0.0),
        "prototype" => native_builtin_prototype(12),
        "for" => NativeValue::WebConstructor(13),
        "keyFor" => NativeValue::WebConstructor(14),
        "asyncIterator" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator)),
        "hasInstance" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::HasInstance)),
        "isConcatSpreadable" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::IsConcatSpreadable)),
        "iterator" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator)),
        "match" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Match)),
        "matchAll" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::MatchAll)),
        "replace" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Replace)),
        "search" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Search)),
        "species" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Species)),
        "split" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Split)),
        "toPrimitive" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::ToPrimitive)),
        "toStringTag" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)),
        "unscopables" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Unscopables)),
        "dispose" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::Dispose)),
        "asyncDispose" => NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncDispose)),
        _ => NativeValue::Undefined,
    }
}
"#);
    // Keep the common reads out of the large builtin dispatcher. The
    // special properties on sockets and emitters still take precedence.
    out.push_str(&byte_subclass_guards(module, r#"
// Share literal conversion and its cleanup across all static property reads.
// A separate entry point also avoids constructing a key for intrinsic lengths.
fn native_value_get_static(value: NativeValue, key: &'static str) -> NativeValue {
    if key == "length" {
        match &value {
            NativeValue::Array(array) => return NativeValue::Number(runtime::array_len(array)),
            NativeValue::String(text) => return NativeValue::Number(text.encode_utf16().count() as f64),
            _ => {}
        }
    }
    native_value_get(value, runtime::JsString::literal(key))
}
fn native_value_get(value: NativeValue, key: runtime::JsString) -> NativeValue {
    if native_value_is_data_view(&value)
        && !native_value_has_own(value.clone(), key.clone())
        && let Some(property) = native_data_view_property(&value, &key)
    {
        return property;
    }
    if matches!(value, NativeValue::Instance(_)) && let Some(element) = native_byte_subclass_get(&value, &key) { return element; }
    match &value {
        NativeValue::Regex(regex) if native_value_has_own(native_regex_properties(regex).clone(), key.clone()) =>
            native_value_get(native_regex_properties(regex).clone(), key),
        NativeValue::Object(object) => {
            if let Some(method) = native_emitter_property(&value, &key) { return method; } native_async_storage_read_guard(&value, &key);
            if let Some(property) = native_net_socket_property(&value, &key) { return property; }
            if object.was_weak_key()
                && let Some(found) = native_getter_read_with_receiver(&value, &key, &value)
            {
                return found;
            }
            if let Some(own) = object.with(|data| native_property_entry(data, &key)) {
                return own;
            }
            if let Some(prototype) = native_instance_prototype(object) {
                return native_prototype_get(prototype, &key, value);
            }
            native_ordinary_object_missing(object, &key)
        }
        NativeValue::Record(_, object) if !object.was_weak_key() => {
            if let Some(method) = native_emitter_property(&value, &key) { return method; } native_async_storage_read_guard(&value, &key);
            native_record_property(object, &key)
        }
        NativeValue::Array(array) if key == "length" => NativeValue::Number(runtime::array_len(array)),
        NativeValue::String(_) if key == "constructor" => NativeValue::WebConstructor(118),
        NativeValue::WebConstructor(118) => match key.well_formed_utf8() {
            Some("name") => NativeValue::String(runtime::string("String")),
            Some("length") => NativeValue::Number(1.0),
            Some("prototype") => native_primitive_prototype(true),
            _ => native_standard_function(NATIVE_STANDARD_STRING, &key).unwrap_or(NativeValue::Undefined),
        },
        NativeValue::String(text) if key == "length" => NativeValue::Number(text.encode_utf16().count() as f64),
        _ => native_builtin_get(value, key),
    }
}
"#));
    out.push_str("fn native_builtin_get(value: NativeValue, key: runtime::JsString) -> NativeValue { if let Some(own) = native_function_shadow(&value, &key) { return own; } if let NativeValue::Host(owner, name) = &value && let Some(found) = native_host_property(owner, name, &key) { return found; } if let Some(found) = native_standard_property(&value, &key) { return found; } if key == \"name\" && let Some(name) = native_builtin_function_name(&value) { return NativeValue::String(runtime::string(name)); } if key == \"prototype\" { match &value { NativeValue::HttpIncomingMessageConstructor => return native_builtin_prototype(107), NativeValue::HttpServerResponseConstructor => return native_builtin_prototype(108), _ => {} } } if matches!(value, NativeValue::DateConstructor) && key == \"prototype\" { return native_builtin_prototype(78); } if matches!(value, NativeValue::WebConstructor(10)) && key == \"isArray\" { return NativeValue::WebConstructor(58); } if matches!(value, NativeValue::MapConstructor | NativeValue::SetConstructor) { return native_collection_static(&value, &key); } if let NativeValue::WebConstructor(kind @ (0..=8 | 11)) = &value && key == \"prototype\" { return native_builtin_prototype(*kind); } if matches!(value, NativeValue::WebConstructor(28)) && key == \"prototype\" { return native_builtin_prototype(28); } if let NativeValue::WebConstructor(k @ 111..=117) = &value { if key == \"name\" { return NativeValue::String(runtime::string(NATIVE_SCHEDULERS[(*k - 111) as usize])); } if key == \"length\" { return NativeValue::Number(if matches!(*k,113|114) { 2.0 } else { 1.0 }); } } if let NativeValue::WebConstructor(k @ (40..=56 | 110)) = &value { return native_builtin_static(*k, &key); } if key == \"from\" && matches!(value,NativeValue::WebConstructor(9)) { return NativeValue::WebConstructor(18); } if key == \"prototype\" && matches!(&value, NativeValue::WebConstructor(10)) { return native_array_prototype_value(); } if key == \"__proto__\" && native_value_is_array(&value) { return native_value_get_prototype(value); } if matches!(&value, NativeValue::WebConstructor(12)) { return native_symbol_static(&key); } if key == \"size\" && let Some(map) = native_map_subclass_storage(&value, \"size\") { return NativeValue::Number(map.with(|map| map.entries.len() as f64)); } if matches!(&value, NativeValue::ObjectConstructor) { match key.well_formed_utf8() { Some(\"getPrototypeOf\") => return NativeValue::WebConstructor(16), Some(\"prototype\") => return native_object_prototype_value(), Some(\"name\") => return NativeValue::String(runtime::string(\"Object\")), Some(\"length\") => return NativeValue::Number(1.0), _ => {} } } if let NativeValue::Wasm(wasm) = &value { return native_wasm_get(wasm, &key); } if let NativeValue::Zlib(zlib) = &value { return native_zlib_get(zlib, &key); } if let Some(method) = native_emitter_property(&value, &key) { return method; } native_async_storage_read_guard(&value, &key); if matches!(&value, NativeValue::WebConstructor(9)) && key == \"prototype\" { return native_uint8_array_prototype(); } if native_value_is_async_generator(&value) { return match key.well_formed_utf8().unwrap_or(\"\") { \"next\" => NativeValue::AsyncGeneratorMethod(0), \"return\" => NativeValue::AsyncGeneratorMethod(1), \"throw\" => NativeValue::AsyncGeneratorMethod(2), _ => native_value_missing_kind(&key, \"AsyncGenerator\") }; } if native_value_is_sync_generator(&value) { return match key.well_formed_utf8().unwrap_or(\"\") { \"next\" => NativeValue::SyncGeneratorMethod(0), \"return\" => NativeValue::SyncGeneratorMethod(1), \"throw\" => NativeValue::SyncGeneratorMethod(2), _ => native_value_missing_kind(&key, \"Generator\") }; } if matches!(&value, NativeValue::ArrayIterator(_)) { return if key == \"next\" { NativeValue::ArrayIteratorNext } else { native_value_missing_kind(&key, \"Array Iterator\") }; } if matches!(&value, NativeValue::MapValuesIterator(_)) { return if key == \"next\" { NativeValue::MapValuesNext } else { native_value_missing_kind(&key, \"Map Iterator\") }; } ");
    out.push_str("if let NativeValue::InstanceMethod(slot, class) = &value { let store = NativeValue::Object(native_instance_method_properties(*slot, *class)); if native_value_has_own(store.clone(), key.clone()) { return native_value_get(store, key); } } ");
    out.push_str("if key == \"raw\" && let Some(Some(raw)) = native_array_own_property(&value, &key) { return raw; } if let NativeValue::NullConstructor(store) = &value { return native_value_get(NativeValue::Object(store.clone()), key); } if let NativeValue::BufferConstructor(store) = &value { return native_value_get(NativeValue::Object(store.clone()), key); } if let NativeValue::BufferStatic(index) = &value { return match key.well_formed_utf8().unwrap_or(\"\") { \"name\" => NativeValue::String(runtime::string(native_buffer_static_name(*index))), _ => NativeValue::Undefined }; } if let NativeValue::Proxy(proxy) = &value { return native_proxy_get(proxy, NativeValue::String(key.clone()), value.clone()); } if let NativeValue::WeakRef(store) = &value { return if key == \"deref\" { NativeValue::WeakRefMethod(store.clone()) } else if let Some(own) = store.with(|data| data.entries.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone())) { own } else { native_value_missing_kind(&key, \"WeakRef\") }; } if let NativeValue::FinalizationRegistry(store) = &value { return match key.well_formed_utf8().unwrap_or(\"\") { \"register\" => NativeValue::FinalizationRegistryMethod(store.clone(), 0), \"unregister\" => NativeValue::FinalizationRegistryMethod(store.clone(), 1), _ => native_value_missing_kind(&key, \"FinalizationRegistry\") }; } if let NativeValue::Readline(id) = &value { return match key.well_formed_utf8().unwrap_or(\"\") { \"question\" => NativeValue::ReadlineMethod(*id, 0), \"close\" => NativeValue::ReadlineMethod(*id, 1), \"on\" | \"addListener\" => NativeValue::ReadlineMethod(*id, 2), _ => native_value_missing_kind(&key, \"readline.Interface\") }; } if matches!(&value, NativeValue::String(_)) { let method = match key.well_formed_utf8().unwrap_or(\"\") { \"split\" => Some(0), \"startsWith\" => Some(1), \"slice\" => Some(2), \"includes\" => Some(3), \"endsWith\" => Some(4), \"trim\" => Some(5), \"trimStart\" => Some(6), \"trimEnd\" => Some(7), \"toLowerCase\" => Some(8), \"toUpperCase\" => Some(9), \"substring\" => Some(10), \"substr\" => Some(11), \"repeat\" => Some(12), \"charAt\" => Some(13), \"charCodeAt\" => Some(14), \"codePointAt\" => Some(15), \"indexOf\" => Some(16), \"lastIndexOf\" => Some(17), \"localeCompare\" => Some(18), \"isWellFormed\" => Some(19), \"toWellFormed\" => Some(20), \"padStart\" => Some(21), \"padEnd\" => Some(22), \"match\" => Some(23), \"replace\" => Some(25), \"normalize\" => Some(29), \"toString\" | \"valueOf\" => Some(30), _ => None }; if let Some(method) = method { return NativeValue::StringMethod(method); } } if native_value_is_array(&value) && !matches!(&value, NativeValue::Array(array) if runtime::array_property_get(array, &key).is_some()) { if let Some(method) = native_array_dyn_method_index(&key) { return NativeValue::ArrayDynMethod(method); } } if (key == \"every\" || key == \"some\") && native_value_is_array(&value) && !matches!(&value, NativeValue::Array(array) if runtime::array_property_get(array, &key).is_some()) { return NativeValue::ArrayPredicateMethod(key == \"every\"); } if key == \"indexOf\" { if let NativeValue::Array(array) = &value { return runtime::array_property_get(array, &key).unwrap_or(NativeValue::ArrayIndexOfMethod); } if native_value_is_array(&value) { return NativeValue::ArrayIndexOfMethod; } } if key == \"push\" || key == \"unshift\" { if let Some(method) = native_array_mutation_property(&value, &key) { return method; } } if key == \"map\" { if let Some(method) = native_array_map_property(&value) { return method; } } if key == \"call\" && matches!(&value, NativeValue::ObjectConstructor | NativeValue::ObjectIsPrototypeOf | NativeValue::ObjectToString | NativeValue::ObjectHasOwnProperty | NativeValue::TypedArrayToStringTag | NativeValue::ErrorPrototypeToString | NativeValue::SyncGeneratorMethod(_) | NativeValue::AsyncGeneratorMethod(_) | NativeValue::MapValuesNext | NativeValue::ArrayIteratorNext | NativeValue::IteratorIdentity | NativeValue::Bound(_) | NativeValue::ArrayMapMethod | NativeValue::ArrayMutationMethod(_) | NativeValue::ArrayPredicateMethod(_) | NativeValue::ArrayDynMethod(_) | NativeValue::ArrayIndexOfMethod | NativeValue::StringMethod(_)) { return NativeValue::FunctionCall; } if key == \"bind\" && native_value_is_function(&value) { return NativeValue::BindIntrinsic; } if let Some(value) = native_regex_property(&value, &key) { return value; } if let Some(found) = native_getter_read(&value, &key) { return found; } ");
    // Every class variant holds a NativeClass. Reuse the existing tag lookup
    // and the original receiver instead of duplicating this body per class.
    if !module.classes.is_empty() && types.iter().any(|ty| matches!(ty, Type::Classval { .. })) {
        out.push_str(
            r#"
    if let Some(class) = native_value_class(&value) {
        if key == "prototype" {
            return native_method_prototype(class, value);
        }
        if key == "name" {
            return native_class_get(class, &key).unwrap_or_else(|| NativeValue::String(runtime::string(native_class_js_name(class))));
        }
        if let Some(own) = native_class_value_get(class, &key, &value) {
            return own;
        }
        let conversion = key == "toString" || key == "valueOf";
        if !conversion && let Some(inherited) = native_function_inherited(&value, &key) {
            return inherited;
        }
        native_function_data_key(&key);
        return native_class_get(class, &key)
            .or_else(|| native_class_function_static(class, &key))
            .or_else(|| native_class_stream_static(class, &key))
            .unwrap_or_else(|| if key == "stackTraceLimit" && native_runtime_error_class(class) {
                NativeValue::Number(10.)
            } else if conversion {
                native_function_inherited(&value, &key).unwrap_or(NativeValue::Undefined)
            } else {
                NativeValue::Undefined
            });
    }
"#,
        );
    }
    out.push_str("match value { NativeValue::Bound(bound) => { if let Some(value) = native_bound_intrinsic(&bound, &key) { return value; } if let Some(value) = native_function_inherited(&NativeValue::Bound(bound.clone()), &key) { return value; } native_function_data_key(&key); native_bound_properties(&bound).with(|data| data.entries.iter().find(|(k,_)| *k == key).map(|(_,v)| v.clone()).unwrap_or(NativeValue::Undefined)) }, NativeValue::Callable(function) => native_callable_get(function, key), NativeValue::RawJson(raw) => if key == \"rawJSON\" { NativeValue::String(raw.text()) } else { NativeValue::Undefined }, NativeValue::Record(_,object) => native_record_property(&object, &key), NativeValue::Undefined => runtime::throw_type_error(format!(\"Cannot read properties of undefined (reading '{}')\", key)), NativeValue::Null => runtime::throw_type_error(format!(\"Cannot read properties of null (reading '{}')\", key)), NativeValue::ArrayBuffer(bytes) => if key == \"byteLength\" { NativeValue::Number(runtime::bytes_byte_len(&bytes)) } else { native_value_missing_kind(&key, \"ArrayBuffer\") }, NativeValue::WebBytesStream(_) => native_value_missing_kind(&key, \"ReadableStream\"), NativeValue::WebBytesReader(_) => native_value_missing_kind(&key, \"ReadableStreamDefaultReader\"), NativeValue::HttpResponse(response) => native_fetch_response_get(response, &key), NativeValue::FetchRequest(request) => native_fetch_request_get(request, &key), NativeValue::Headers(response) => native_headers_get(response, &key), NativeValue::Promise(promise) => native_promise_property(&promise, &key), NativeValue::PromiseConstructor => match key.well_formed_utf8().unwrap_or(\"\") { \"resolve\" => NativeValue::PromiseStaticMethod(0), \"reject\" => NativeValue::PromiseStaticMethod(1), \"all\" => NativeValue::PromiseStaticMethod(2), _ => native_value_missing_kind(&key, \"Promise constructor\") }, NativeValue::TracingChannel(handle) => native_tracing_channel_get(handle, &key), NativeValue::DiagnosticsChannel(handle) => match key.well_formed_utf8().unwrap_or(\"\") { \"subscribe\" => NativeValue::DiagnosticsChannelMethod(handle, 0), \"unsubscribe\" => NativeValue::DiagnosticsChannelMethod(handle, 1), \"publish\" => NativeValue::DiagnosticsChannelMethod(handle, 2), \"name\" => NativeValue::String(runtime::diagnostics_chan_name::<NativeValue>(handle)), \"hasSubscribers\" => NativeValue::Boolean(runtime::diagnostics_chan_has_subscribers::<NativeValue>(handle)), _ => native_value_missing_kind(&key, \"diagnostics_channel.Channel\") }, NativeValue::Map(map) => { if key == \"size\" { NativeValue::Number(map.with(|m| m.entries.len() as f64)) } else { native_value_missing_kind(&key, \"map\") } }, NativeValue::Array(array) => { if key == \"length\" { NativeValue::Number(runtime::array_len(&array)) } else if let Some(value) = runtime::array_property_get(&array, &key) { value } else if let Ok(i) = key.parse::<usize>() { if key == i.to_string() && runtime::array_state(&array, i as f64) == 1.0 { runtime::array_get(&array, i as f64) } else { NativeValue::Undefined } } else { native_value_missing_kind(&key, \"array\") } }, NativeValue::String(s) => { if key == \"length\" { NativeValue::Number(s.unit_len() as f64) } else if let Ok(index) = key.parse::<usize>() { if key == index.to_string() { (index < s.unit_len()).then(|| NativeValue::String(s.units().string(index..index + 1))).unwrap_or(NativeValue::Undefined) } else { NativeValue::Undefined } } else { native_value_missing_kind(&key, \"string\") } },\n");
    out.push_str("NativeValue::InstanceMethod(..) if matches!(key.well_formed_utf8(), Some(\"constructor\" | \"hasOwnProperty\" | \"isPrototypeOf\" | \"toString\" | \"valueOf\")) => native_function_inherited(&value, &key).unwrap_or(NativeValue::Undefined),\n");
    out.push_str(
        r#"NativeValue::InstanceSymbolMethod(_, symbol) if key == "name" => {
    let mut name = runtime::JsStringBuilder::new();
    if let Some(description) = runtime::symbol_description(&symbol) {
        name.push('[');
        name.push_str(&description);
        name.push(']');
    }
    NativeValue::String(name.finish())
},
"#,
    );
    out.push_str("NativeValue::Deprecated(state) => match key.well_formed_utf8().unwrap_or(\"\") { \"name\" => NativeValue::String(runtime::string(\"deprecated\")), \"length\" => native_value_get(runtime::array_values(&state)[0].clone(), key), _ => native_value_missing_kind(&key, \"function\") },\n");
    out.push_str("NativeValue::FormData(_) => match key.well_formed_utf8().unwrap_or(\"\") { \"append\" => NativeValue::FormDataMethod(0), \"set\" => NativeValue::FormDataMethod(1), \"get\" => NativeValue::FormDataMethod(2), \"getAll\" => NativeValue::FormDataMethod(3), \"has\" => NativeValue::FormDataMethod(4), \"delete\" => NativeValue::FormDataMethod(5), \"entries\" => NativeValue::FormDataMethod(6), \"keys\" => NativeValue::FormDataMethod(7), \"values\" => NativeValue::FormDataMethod(8), \"forEach\" => NativeValue::FormDataMethod(9), _ => native_value_missing_kind(&key, \"FormData\") }, NativeValue::FormDataIterator(..) => match key.well_formed_utf8().unwrap_or(\"\") { \"next\" => NativeValue::FormDataMethod(20), _ => native_value_missing_kind(&key, \"FormData Iterator\") },\n");
    out.push_str("NativeValue::SearchParamsIterator(..) if key == \"next\" => NativeValue::SearchParamsMethod(11), NativeValue::BlockList(list) => native_block_list_get(list, key), NativeValue::SearchParams(params) => match key.well_formed_utf8().unwrap_or(\"\") { \"set\" => NativeValue::SearchParamsMethod(0), \"toString\" => NativeValue::SearchParamsMethod(1), \"append\" => NativeValue::SearchParamsMethod(2), \"get\" => NativeValue::SearchParamsMethod(3), \"has\" => NativeValue::SearchParamsMethod(4), \"delete\" => NativeValue::SearchParamsMethod(5), \"sort\" => NativeValue::SearchParamsMethod(6), \"getAll\" => NativeValue::SearchParamsMethod(7), \"entries\" => NativeValue::SearchParamsMethod(8), \"keys\" => NativeValue::SearchParamsMethod(9), \"values\" => NativeValue::SearchParamsMethod(10), \"size\" => NativeValue::Number(runtime::search_params_size(&params)), _ => native_value_missing_kind(&key, \"URLSearchParams\") },\n");
    let mut arms = Vec::new();
    for (i, t) in types.iter().enumerate() {
        if let Type::Record { shape_id } = t {
            let r = &module.records[*shape_id];
            if record_storage::shared(r, module) {
                continue;
            }
            let mut arm = String::new();
            if let Some(value) = &r.index_value {
                let value = boxed(value, "v.clone()", module);
                writeln!(arm, "NativeValue::V{i}(object) => object.with(|o| o.overflow.iter().find(|(k,_)| *k == key).map(|(_,v)| {value}).unwrap_or_else(|| native_value_missing(&key))),").unwrap();
                arms.push((i, arm));
                continue;
            }
            writeln!(
                arm,
                "NativeValue::V{i}(object) => object.with(|o| {{ if !key.is_well_formed() {{ return NativeValue::Undefined; }} match key.well_formed_utf8().unwrap_or_else(|| unreachable!(\"ill-formed keys were checked before fixed-field dispatch\")) {{"
            )
            .unwrap();
            for (index, f) in r.fields.iter().enumerate() {
                let stored = format!(
                    "o.{}.clone().map(|v| {}).unwrap_or(NativeValue::Undefined)",
                    field_name(&f.name),
                    boxed(&f.r#type, "v", module)
                );
                let value = if r.tuple {
                    let projected = checked(
                        &f.r#type,
                        &format!("runtime::array_get(source, {}.0)", index),
                        module,
                    );
                    let projected = boxed(&f.r#type, &projected, module);
                    format!("if let Some(source) = &o.source {{ {projected} }} else {{ {stored} }}")
                } else {
                    stored
                };
                writeln!(arm, "{:?} => {value},", f.name).unwrap();
            }
            if r.tuple {
                writeln!(
                    arm,
                    "\"length\" => NativeValue::Number(o.source.as_ref().map(runtime::array_len).unwrap_or({}.0)),",
                    r.fields.len()
                )
                .unwrap();
            }
            writeln!(arm, "_ => native_value_missing(&key) }} }}),").unwrap();
            arms.push((i, arm));
        }
    }
    property_groups(out, &mut helpers, &arms, "record");
    out.push_str("NativeValue::Url(url) => match key.well_formed_utf8().unwrap_or(\"\") { \"href\" => NativeValue::String(runtime::url_href(&url)), \"origin\" => NativeValue::String(runtime::url_origin(&url)), \"protocol\" => NativeValue::String(runtime::url_protocol(&url)), \"username\" => NativeValue::String(runtime::url_username(&url)), \"password\" => NativeValue::String(runtime::url_password(&url)), \"host\" => NativeValue::String(runtime::url_host(&url)), \"hostname\" => NativeValue::String(runtime::url_hostname(&url)), \"port\" => NativeValue::String(runtime::url_port(&url)), \"pathname\" => NativeValue::String(runtime::url_pathname(&url)), \"search\" => NativeValue::String(runtime::url_search(&url)), \"hash\" => NativeValue::String(runtime::url_hash(&url)), \"searchParams\" => NativeValue::SearchParams(runtime::url_search_params(&url)), _ => native_value_missing_kind(&key, \"URL\") }, NativeValue::Symbol(symbol) => { if key == \"description\" { runtime::symbol_description(&symbol).map(|s| NativeValue::String(s)).unwrap_or(NativeValue::Undefined) } else { native_value_missing_kind(&key, \"symbol\") } }, NativeValue::Regex(regex) => match key.well_formed_utf8().unwrap_or(\"\") { \"source\" => NativeValue::String(runtime::regex_source(&regex)), \"flags\" => NativeValue::String(runtime::regex_flags(&regex)), \"test\" => NativeValue::StringMethod(24), \"exec\" => NativeValue::WebConstructor(35), _ => native_value_missing_kind(&key, \"regex\") }, NativeValue::Date(_) if key == \"constructor\" => NativeValue::DateConstructor, NativeValue::Date(_) => native_date_method(&key).unwrap_or_else(|| native_value_missing_kind(&key, \"date\")), NativeValue::Number(_) => native_value_missing_kind(&key, \"number\"),\n");
    for (i, t) in types.iter().enumerate() {
        if matches!(t, Type::Bytes { .. }) {
            let buffer = if *t == Type::bytes() {
                "runtime::bytes_is_buffer(&bytes)"
            } else {
                "false"
            };
            let offset = if *t == Type::bytes() {
                "NativeValue::Number(runtime::bytes_byte_offset(&bytes))"
            } else {
                "runtime::throw_type_error(\"js-rust: floating typed array byteOffset is not ported\".into())"
            };
            writeln!(out, "NativeValue::V{i}(bytes) => {{ if !key.is_well_formed() {{ return NativeValue::Undefined; }} if let Ok(index) = key.parse::<usize>() {{ if key == index.to_string() {{ return if (index as f64) < runtime::bytes_len(&bytes) {{ NativeValue::Number(runtime::bytes_get(&bytes, index as f64)) }} else {{ NativeValue::Undefined }}; }} }} match key.well_formed_utf8().unwrap_or_else(|| unreachable!(\"ill-formed keys were checked before fixed-field dispatch\")) {{ \"length\" => NativeValue::Number(runtime::bytes_len(&bytes)), \"byteLength\" => NativeValue::Number(runtime::bytes_byte_len(&bytes)), \"byteOffset\" => {offset}, \"buffer\" => NativeValue::ArrayBuffer(runtime::bytes_array_buffer(&bytes)), \"undefined\" => {{ let owner = runtime::WeakKey::new(&bytes); runtime::weak_map_get::<NativeValue>(&owner, &owner).unwrap_or(NativeValue::Undefined) }}, \"then\" => NativeValue::Undefined, _ => native_bytes_expando_get(&bytes, &key, {buffer}), }} }},").unwrap();
        }
        if matches!(t, Type::Set { .. }) {
            writeln!(out, "NativeValue::V{i}(set) => {{ if key == \"size\" {{ NativeValue::Number(set.storage.with(|set| set.entries.len() as f64)) }} else {{ native_value_missing_kind(&key, \"set\") }} }},").unwrap();
        }
        if matches!(t, Type::Map { .. }) && specialized(t, module) {
            writeln!(
                out,
                "NativeValue::V{i}(map) => if key == \"size\" {{ NativeValue::Number(map.storage.with(|map| map.entries.len() as f64)) }} else {{ native_value_missing_kind(&key, \"map\") }},"
            )
            .unwrap();
        }
    }
    for (i, t) in types.iter().enumerate() {
        if *t == Type::Child {
            writeln!(out, "NativeValue::V{i}(child) => match key.well_formed_utf8().unwrap_or(\"\") {{ \"stdin\" => native_child_pipe(&child, 0), \"stdout\" => native_child_pipe(&child, 1), \"stderr\" => native_child_pipe(&child, 2), \"pid\" => runtime::child_pid(&child).map(NativeValue::Number).unwrap_or(NativeValue::Undefined), \"exitCode\" => runtime::child_exit_code(&child).map(NativeValue::Number).unwrap_or(NativeValue::Null), \"signalCode\" => runtime::child_signal_code(&child).map(NativeValue::String).unwrap_or(NativeValue::Null), \"killed\" => NativeValue::Boolean(runtime::child_killed(&child)), \"kill\" => NativeValue::ChildMethod(child), \"on\" => NativeValue::Host(\"ChildProcess\", \"on\"), \"once\" => NativeValue::Host(\"ChildProcess\", \"once\"), \"addListener\" => NativeValue::Host(\"ChildProcess\", \"addListener\"), \"unref\" => NativeValue::Host(\"ChildProcess\", \"unref\"), \"then\" => NativeValue::Undefined, _ => runtime::throw_type_error(\"js-rust: ChildProcess member is not ported\".into()) }},").unwrap();
        }
        if *t == Type::Stats {
            // `stat.isFile()` on a Stats handed to `fs.stat(path, cb)` (isexe).
            writeln!(out, "NativeValue::V{i}(stats) => match key.well_formed_utf8().unwrap_or(\"\") {{ \"isFile\" => NativeValue::StatsMethod(Box::new(NativeValue::V{i}(stats.clone())), 0), \"isDirectory\" => NativeValue::StatsMethod(Box::new(NativeValue::V{i}(stats.clone())), 1), \"isSymbolicLink\" => NativeValue::StatsMethod(Box::new(NativeValue::V{i}(stats.clone())), 2), \"isSocket\" => NativeValue::StatsMethod(Box::new(NativeValue::V{i}(stats.clone())), 3), \"size\" => NativeValue::Number(runtime::stats_size(&stats)), \"mode\" => NativeValue::Number(runtime::stats_mode(&stats)), \"uid\" => NativeValue::Number(runtime::stats_uid(&stats)), \"gid\" => NativeValue::Number(runtime::stats_gid(&stats)), \"dev\" => NativeValue::Number(runtime::stats_dev(&stats)), \"ino\" => NativeValue::Number(runtime::stats_ino(&stats)), \"blocks\" => NativeValue::Number(runtime::stats_blocks(&stats)), \"nlink\" => NativeValue::Number(runtime::stats_nlink(&stats)), \"atimeMs\" => NativeValue::Number(runtime::stats_atime_ms(&stats)), \"mtimeMs\" => NativeValue::Number(runtime::stats_mtime_ms(&stats)), \"mtime\" => NativeValue::Date(runtime::stats_mtime_date(&stats)), \"atime\" => NativeValue::Date(runtime::stats_atime_date(&stats)), other @ (\"isBlockDevice\" | \"isCharacterDevice\" | \"isFIFO\" | \"rdev\" | \"blksize\" | \"ctimeMs\" | \"birthtimeMs\" | \"ctime\" | \"birthtime\") => runtime::throw_error_code(format!(\"js-rust: Stats.{{other}} on an erased Stats value is not ported\"), \"JSR1031\"), _ => native_value_missing_kind(&key, \"Stats\") }},").unwrap();
        }
    }
    let mut arms = Vec::new();
    for (i, t) in types.iter().enumerate() {
        if let Type::Array { elem } = t
            && **elem != Type::Dyn
        {
            let value = boxed(elem, "runtime::array_get(&array, index as f64)", module);
            let property = boxed(elem, "value", module);
            arms.push((i, format!("NativeValue::V{i}(array) => {{ if key == \"length\" {{ NativeValue::Number(runtime::array_len(&array)) }} else if let Some(value) = runtime::array_property_get(&array, &key) {{ {property} }} else if let Ok(index) = key.parse::<usize>() {{ if key == index.to_string() && runtime::array_state(&array, index as f64) == 1.0 {{ {value} }} else {{ NativeValue::Undefined }} }} else {{ native_value_missing_kind(&key, \"array\") }} }},\n")));
        }
    }
    property_groups(out, &mut helpers, &arms, "array");
    if !module.classes.is_empty() {
        let method_slots = instance_method_slots(module);
        let getters = module
            .functions
            .iter()
            .filter(|f| f.name.contains(".get:") && f.params.len() == 1)
            .map(|f| (f.name.as_str(), f))
            .collect::<std::collections::HashMap<_, _>>();
        let getter_call = |index: usize, method: &str| -> Option<String> {
            if getters.is_empty() {
                return None;
            }
            let owner = &module.classes[instance_method_owner(module, index, method)];
            let name = format!("%{}.get:{method}", owner.name);
            let getter = getters.get(name.as_str())?;
            let receiver = checked(
                &getter.params[0].r#type,
                "NativeValue::Instance(object.clone())",
                module,
            );
            let call = format!("{}({receiver})", function_name(&getter.name));
            Some(if getter.call_result() == Type::Void {
                format!("{{ {call}; NativeValue::Undefined }}")
            } else {
                boxed(&getter.call_result(), &call, module)
            })
        };
        let mut canonical_methods = std::collections::HashMap::new();
        for (slot, (kind, name)) in method_slots.iter().enumerate() {
            if let Some(function) = module.method(&module.classes[*kind].name, name) {
                canonical_methods
                    .entry(function.name.clone())
                    .or_insert(slot);
            }
        }
        // `super.total` reads the accessor that one class itself declares.
        helpers.push_str("fn native_class_own_accessor(class: NativeClass, key: &runtime::JsString, receiver: &NativeValue) -> Option<NativeValue> { let NativeValue::Instance(object) = receiver else { return None }; match (native_class_layout(class), key.well_formed_utf8().unwrap_or_default()) {
");
        for (index, class) in module.classes.iter().enumerate() {
            for method in &class.method_names {
                if let Some(value) = getter_call(index, method) {
                    writeln!(helpers, "({index}, {method:?}) => Some({value}),").unwrap();
                } else if module.method(&class.name, method).is_none() {
                    writeln!(helpers, "({index}, {method:?}) => runtime::throw_error_code(\"js-rust: the inherited member '{method}' was not lowered\".into(), \"JSR1031\"),").unwrap();
                }
            }
        }
        helpers.push_str(
            "_ => { let _ = object; None } } }
",
        );
        // Compiled decorators read the descriptor from ctor.prototype and
        // write it back with defineProperty. Materialize this object once
        // per live constructor. Inherited methods are not own descriptors.
        helpers.push_str("fn native_error_instance_prototype(class: NativeClass) -> NativeValue { match native_class_layout(class) {\n");
        for (index, ty) in types.iter().enumerate() {
            if let Type::Classval { class_name } = ty {
                let layout = module.class_index(class_name);
                writeln!(
                    helpers,
                    "{layout} => native_method_prototype(class, NativeValue::V{index}(class)),"
                )
                .unwrap();
            }
        }
        helpers.push_str(r#"
        _ => native_method_prototype(class, NativeValue::Undefined),
    }
}
fn native_method_prototype(class: NativeClass, constructor: NativeValue) -> NativeValue {
    let store = native_class_properties(class);
    if let Some(name) = native_stream_class_name(class) {
        let prototype = native_stream_prototype(name).expect("a stream class");
        if !native_value_has_own(prototype.clone(), runtime::string("constructor")) {
            native_define_ordinary_data_descriptor(&prototype, &runtime::string("constructor"), runtime::DataDescriptor {
                value: Some(constructor), writable: Some(true), enumerable: Some(false), configurable: Some(true),
            });
        }
        return prototype;
    }
    if let Some(value) = store.with(|data| data.entries.iter().find(|(key,_)| key == "prototype").map(|(_,v)| v.clone())) {
        return value;
    }
    let prototype = if native_runtime_error_class(class) {
        let prototype = if let Some(parent) = native_class_parent(class) {
            let object = runtime::Gc::new(NativeRecordData {
                null_prototype: false, symbol_properties: None,
                entries: Vec::new(), hash_index: NativeHashIndex::default(),
            });
            native_set_instance_prototype(&object, native_error_instance_prototype(parent));
            let prototype = NativeValue::Object(object);
            if native_class_js_name(class) == native_value_string(native_error_default_name(class)).as_ref() {
                for (key, value) in [("name", native_error_default_name(class)), ("message", NativeValue::String(runtime::string("")))] {
                    native_define_ordinary_data_descriptor(&prototype, &runtime::string(key), runtime::DataDescriptor {
                        value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
                    });
                }
            }
            prototype
        } else {
            native_error_prototype_value()
        };
        if !matches!(constructor, NativeValue::Undefined) {
            native_define_ordinary_data_descriptor(&prototype, &runtime::string("constructor"), runtime::DataDescriptor {
                value: Some(constructor), writable: Some(true), enumerable: Some(false), configurable: Some(true),
            });
        }
        store.with_mut(|data| native_record_define(&mut data.entries, runtime::string("prototype"), prototype.clone()));
        prototype
    } else {
        let prototype = if matches!(constructor, NativeValue::Undefined) {
            let prototype = NativeValue::Object(runtime::Gc::new(NativeRecordData {
                null_prototype: false, symbol_properties: None,
                entries: Vec::new(), hash_index: NativeHashIndex::default(),
            }));
            store.with_mut(|data| native_record_define(&mut data.entries, runtime::string("prototype"), prototype.clone()));
            prototype
        } else {
            native_function_prototype(constructor)
        };
        // `Object.getPrototypeOf(Child.prototype)` is the parent's prototype.
        if let Some(parent) = native_class_parent(class)
            && let NativeValue::Object(object) = &prototype
        {
            native_set_instance_prototype(object, native_error_instance_prototype(parent));
        }
        prototype
    };
    let kind = native_class_layout(class);
    let methods: &[(&str,usize)] = match kind {
"#);
        for (layout, class) in module.classes.iter().enumerate() {
            let mut methods = String::new();
            for name in &class.method_names {
                if let Some(method) = module.method(&class.name, name)
                    && let Some(slot) = canonical_methods.get(&method.name)
                    && !method.name.contains(".get:")
                    && !method.name.contains(".set:")
                {
                    write!(methods, "({name:?},{slot}),").unwrap();
                }
            }
            if !methods.is_empty() {
                writeln!(helpers, "{layout} => &[{methods}],").unwrap();
            }
        }
        helpers.push_str(r#"
        _ => &[],
    };
    for &(name, slot) in methods {
        native_define_ordinary_data_descriptor(&prototype, &runtime::string(name), runtime::DataDescriptor {
            value: Some(NativeValue::InstanceMethod(slot, class.0)),
            writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    prototype
}
fn native_method_read(class: NativeClass, owner: usize, slot: usize, key: &runtime::JsString) -> NativeValue {
    let id = native_instance_method_class(class, owner);
    // A subclass prototype can hold an assigned method that shadows the
    // declared one.
    let mut current = class;
    loop {
        let declaring = current.0 == id;
        let store = native_class_properties(current);
        if let Some(prototype) = store.with(|data| data.entries.iter().find(|(name,_)| name == "prototype").map(|(_,v)| v.clone()))
            && (declaring || native_value_has_own(prototype.clone(), key.clone()))
        {
            return native_value_get(prototype, key.clone());
        }
        match native_class_parent(current) {
            Some(parent) if !declaring => current = parent,
            _ => return NativeValue::InstanceMethod(slot, id),
        }
    }
}
fn native_class_dynamic_member(
    mut class: NativeClass, key: &runtime::JsString, receiver: NativeValue,
) -> Option<NativeValue> {
    loop {
        let store = native_class_properties(class);
        let prototype = store.with(|data| data.entries.iter()
            .find(|(name, _)| name == "prototype").map(|(_, value)| value.clone()));
        match prototype {
            Some(prototype) => {
                if matches!(prototype, NativeValue::Object(_) | NativeValue::Record(..))
                    && native_value_has_own(prototype.clone(), key.clone())
                {
                    return Some(native_prototype_get(prototype, key, receiver));
                }
            }
            // A built-in prototype that nothing has read still has its default
            // `name`, which the instance already carries: an ancestor's
            // materialized `Error.prototype.name` must not shadow it.
            None if key == "name" && native_runtime_error_class(class) => return None,
            None => {}
        }
        if let Some(value) = native_class_foreign_member(class, key, &receiver) {
            return Some(value);
        }
        class = native_class_parent(class)?;
    }
}
"#);
        out.push_str("NativeValue::Instance(object) => { if let Some(value) = object.with(|o| o.error.as_ref().and_then(|e| e.own.iter().find(|(name,_)| name == &key).map(|(_,v)| v.clone()))) { return value; } if let Some(value) = native_dom_event_property(&object, &key) { return value; } if key == \"constructor\" { let class = object.with(|object| object.class); if let Some(value) = native_class_properties(class).with(|data| data.entries.iter().find(|(name, _)| name == &key).map(|(_, value)| value.clone())) { return value; } return match native_class_layout(class) {\n");
        for (index, class) in module.classes.iter().enumerate() {
            let class_type = Type::Classval {
                class_name: class.name.clone(),
            };
            let value_index = types
                .iter()
                .position(|ty| *ty == class_type)
                .expect("represented class value");
            writeln!(out, "{index} => NativeValue::V{value_index}(class),").unwrap();
        }
        out.push_str("_ => unreachable!(\"validated class layout\"), }; } if !key.is_well_formed() { return NativeValue::Undefined; } let kind = object.with(|o| o.kind); match kind {\n");
        let mut arms = Vec::new();
        for (i, c) in module.classes.iter().enumerate() {
            let out = &mut String::new();
            writeln!(
                out,
                "{i} => match key.well_formed_utf8().unwrap_or_else(|| unreachable!(\"ill-formed keys were checked before fixed-field dispatch\")) {{"
            )
            .unwrap();
            if c.name == "native_builtin_TextEncoder" {
                out.push_str("\"encoding\" => NativeValue::String(runtime::string(\"utf-8\")),\n");
            }
            if c.name == "native_builtin_TextDecoder" {
                let field =
                    |name: &str| format!("instance_get_{i}_{}(object.clone())", field_name(name));
                writeln!(
                    out,
                    "\"fatal\" => {},\n\"ignoreBOM\" => {},\n\"encoding\" => NativeValue::String(runtime::text_decoder_encoding_name(match {} {{ NativeValue::Number(encoding) => encoding, _ => -1.0 }})),\n\"decode\" => NativeValue::WebConstructor(108),",
                    field("\0js-rust.textDecoder.fatal"),
                    field("\0js-rust.textDecoder.ignoreBOM"),
                    field("\0js-rust.textDecoder.encoding"),
                )
                .unwrap();
            }
            for f in c.fields.iter().filter(|f| !f.name.starts_with('%')) {
                let field = boxed(
                    &f.r#type,
                    &format!("instance_get_{i}_{}(object.clone())", field_name(&f.name)),
                    module,
                );
                if let Some(slot) = module
                    .method(&c.name, &f.name)
                    .and_then(|function| canonical_methods.get(&function.name))
                {
                    let owner = instance_method_owner(module, i, &f.name);
                    writeln!(out, "{:?} => if object.with(|object| object.own_keys.contains(&key)) {{ {field} }} else {{ native_method_read(object.with(|object| object.class), {owner}, {slot}, &key) }},", f.name).unwrap();
                    continue;
                }
                if f.r#type == Type::Dyn {
                    // A potential expando has a reserved slot even before
                    // it exists. Only an own property shadows the prototype.
                    let inherited = getter_call(i, &f.name).unwrap_or_else(|| field.clone());
                    // Error.[[Construct]] keeps a supplied message in the
                    // instance header rather than in `own_keys`; it is still
                    // an own property, and the inherited default is "".
                    let (own, inherited) = if module.class_header_len(c) != 0 && f.name == "message"
                    {
                        (
                            "instance.own_keys.contains(&key) || instance.error.as_ref().is_some_and(|error| !matches!(error.message, NativeValue::Undefined))",
                            "NativeValue::String(runtime::JsString::default())".to_string(),
                        )
                    } else if module.class_header_len(c) != 0 && f.name == "name" {
                        // A runtime-raised error (AssertionError, DOMException
                        // names) carries a name no built-in prototype has.
                        (
                            "instance.own_keys.contains(&key) || instance.error.as_ref().is_some_and(|error| !matches!(&error.name, NativeValue::String(name) if *name == runtime::string(native_error_builtin_name(instance.class))))",
                            inherited,
                        )
                    } else {
                        ("instance.own_keys.contains(&key)", inherited)
                    };
                    writeln!(out, "{:?} => if object.with(|instance| {own}) {{ {field} }} else {{ native_class_dynamic_member(object.with(|instance| instance.class), &key, NativeValue::Instance(object.clone())).unwrap_or_else(|| {inherited}) }},", f.name).unwrap();
                } else {
                    writeln!(out, "{:?} => {},", f.name, field).unwrap();
                }
            }
            let mut class = Some(c);
            let mut methods = std::collections::HashSet::new();
            while let Some(current) = class {
                for method in &current.method_names {
                    methods.insert(method);
                }
                class = current.base.as_deref().and_then(|base| module.class(base));
            }
            let mut methods = methods.into_iter().collect::<Vec<_>>();
            methods.sort();
            for method in methods {
                if c.fields.iter().any(|field| field.name == *method) {
                    continue;
                }
                if let Some(result) = getter_call(i, method) {
                    writeln!(out, "{:?} => {result},", method).unwrap();
                    continue;
                }
                if c.name == "native_builtin_TextDecoder" && method == "decode" {
                    continue;
                }
                if c.name == "native_builtin_TextEncoder" && method == "encode" {
                    out.push_str("\"encode\" => NativeValue::WebConstructor(79),\n");
                    continue;
                }
                if c.name == "native_builtin_TextEncoder" && method == "encodeInto" {
                    out.push_str("\"encodeInto\" => NativeValue::WebConstructor(107),\n");
                    continue;
                }
                // A method belongs to the prototype that declares its
                // implementation, not to each descendant instance kind.
                // Reuse the first slot resolving to that same implementation
                // so inherited reads preserve JavaScript function identity.
                let Some(slot) = module
                    .method(&c.name, method)
                    .and_then(|function| canonical_methods.get(&function.name))
                else {
                    writeln!(out, "{:?} => runtime::throw_type_error(\"js-rust: erased instance method value was not lowered\".into()),", method).unwrap();
                    continue;
                };
                let owner = instance_method_owner(module, i, method);
                writeln!(out, "{:?} => native_method_read(object.with(|object| object.class), {owner}, {slot}, &key),", method).unwrap();
            }
            if c.name.starts_with("native_boxed_") {
                out.push_str("_ => native_boxed_member(&object, &key), },\n");
            } else {
                out.push_str("_ => native_instance_inherited_member(&object, &key), },\n");
            }
            arms.push(std::mem::take(out));
        }
        helpers.push_str("fn native_instance_inherited_member(object: &runtime::Gc<NativeInstance>, key: &runtime::JsString) -> NativeValue { let class = object.with(|instance| instance.class); native_class_dynamic_member(class, key, NativeValue::Instance(object.clone())).or_else(|| native_class_prototype_get(class, key)).or_else(|| native_class_get(class, key)).unwrap_or_else(|| native_instance_missing(object, key)) }\n");
        // A Number, String or Boolean object reads its own properties, then
        // those of the primitive it wraps.
        helpers.push_str("#[allow(dead_code)] fn native_boxed_member(object: &runtime::Gc<NativeInstance>, key: &runtime::JsString) -> NativeValue { if !object.with(|instance| instance.own_keys.contains(key)) && let Some((_, payload)) = native_boxed_payload(&NativeValue::Instance(object.clone())) { let member = native_value_get(payload, key.clone()); if !matches!(member, NativeValue::Undefined) { return member; } } native_instance_inherited_member(object, key) }\n");
        dispatch_groups(
            out,
            &mut helpers,
            arms,
            "get",
            "object:runtime::Gc<NativeInstance>,key:runtime::JsString)->NativeValue",
            "object,key",
        );
        out.push_str("_ => unreachable!(\"validated native instance kind\") } },\n");
    }
    out.push_str("_ => native_value_missing(&key) } }\n");
    callable_dispatch_definitions(&types, module, out);
    out.push_str("fn native_util_promisify(target: NativeValue) -> NativeValue { if !native_value_is_function(&target) { runtime::throw_type_error(\"The original argument must be of type function\".into()); } NativeValue::Promisified(Box::new(target)) }\n");
    // Each matching arm returns, so it can move its payload directly.
    // Failed patterns must leave the original callee untouched for dispatch.
    out.push_str("fn native_value_call(callee: NativeValue, args: Vec<NativeValue>, name: &str) -> NativeValue { native_value_call_with_this(callee, NativeValue::Undefined, args, name) }\nfn native_value_call_with_this(callee: NativeValue, receiver: NativeValue, args: Vec<NativeValue>, name: &str) -> NativeValue { match callee { NativeValue::Callable(function) => native_value_call_compiled(function, receiver, args, name), other => native_builtin_call(other, receiver, args, name), } }\nfn native_builtin_call(callee: NativeValue, receiver: NativeValue, args: Vec<NativeValue>, name: &str) -> NativeValue { if let NativeValue::Host(owner, name) = callee { return native_host_call(owner, name, receiver, args); } if let NativeValue::Wasm(wasm) = callee { return native_wasm_call(wasm, args); } if let NativeValue::Zlib(zlib) = callee { return native_zlib_call(zlib, args); } if matches!(&callee, NativeValue::RegexConstructor) { return native_regex_construct(args, false); } if matches!(&callee, NativeValue::DateConstructor) { return NativeValue::String(runtime::date_to_local_string(runtime::date_now())); } if matches!(&callee, NativeValue::LegacyUnescape) { return native_legacy_unescape(args); } if let NativeValue::Promisified(target) = callee { if let Some(promise) = native_promisified_call(&target, &args) { return promise; } let promise = runtime::promise_new(); let mut forwarded = args; forwarded.push(NativeValue::PromisifyCallback(promise.clone())); let _ = native_value_call(*target, forwarded, \"promisified function\"); return NativeValue::Promise(promise); } if let NativeValue::PromisifyCallback(promise) = callee { let error = args.first().cloned().unwrap_or(NativeValue::Undefined); if matches!(error, NativeValue::Undefined | NativeValue::Null) { let value = args.get(1).cloned().unwrap_or(NativeValue::Undefined); let _ = runtime::promise_fulfill(&promise, value); } else { let _ = runtime::promise_reject(&promise, runtime::caught_value(error)); } return NativeValue::Undefined; } if let NativeValue::NetSocketMethod(socket, method) = callee { return native_net_socket_call(socket, method, receiver, args); } if let NativeValue::NetServerMethod(server, method) = callee { return native_net_server_call(server, method, receiver, args); } if let NativeValue::DgramSocketMethod(socket, method) = callee { return native_dgram_socket_call(socket, method, receiver, args); } if let NativeValue::HttpClientRequestMethod(request, state, method) = callee { return native_http_client_call(request, state, method, receiver, args); } if let NativeValue::HttpIncomingMethod(request, method) = callee { return native_http_incoming_call(request, method, receiver, args); } if let NativeValue::HttpServerResponseMethod(response, method) = callee { return native_http_response_call(response, method, receiver, args); } if let NativeValue::EmitterMethod(owner, method) = callee { let target = if matches!(receiver, NativeValue::Undefined | NativeValue::Null) { *owner } else { receiver }; return native_emitter_invoke_impl(&target, native_emitter_method_name(method), &args, true).unwrap_or(NativeValue::Undefined); } if let NativeValue::StatsMethod(owner, method) = callee { return native_stats_method_call(&owner, method); } if let NativeValue::FileHandleMethod(handle, method) = callee { return native_file_handle_call(handle, method, args); } if let NativeValue::FileWriteStreamMethod(writer, method) = callee { return native_file_write_stream_call(writer, method, receiver, args); } if let NativeValue::ReadlineMethod(id, method) = callee { if method == 2 { return native_readline_on(id, args); } if method == 1 { runtime::readline_close(id); return NativeValue::Undefined; } let query = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string(\"undefined\")); let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined); if !native_value_is_function(&callback) { runtime::throw_type_error(\"readline.question callback must be a function\".into()); } runtime::readline_question(id, &query, Box::new(move |answer| { let _ = native_value_call(callback, vec![NativeValue::String(answer)], \"readline question callback\"); })); return NativeValue::Undefined; } match callee { NativeValue::SyncGeneratorMethod(method) => native_value_sync_generator_invoke(receiver, method, args), NativeValue::AsyncGeneratorMethod(method) => native_value_async_generator_invoke(receiver, [\"next\", \"return\", \"throw\"][method as usize], args), NativeValue::ArrayIteratorNext => match receiver { NativeValue::ArrayIterator(iterator) => match runtime::array_iterator_next_or(&iterator, NativeValue::Undefined) { Some(runtime::ArrayIteratorItem::Value(value)) => native_iterator_result(value, false), Some(runtime::ArrayIteratorItem::Key(key)) => native_iterator_result(NativeValue::Number(key), false), Some(runtime::ArrayIteratorItem::Entry(key, value)) => native_iterator_result(NativeValue::Array(runtime::array_new(vec![NativeValue::Number(key), value])), false), None => native_iterator_result(NativeValue::Undefined, true) }, _ => runtime::throw_type_error(\"Method Array Iterator.prototype.next called on incompatible receiver\".into()) }, NativeValue::MapValuesNext => match receiver { NativeValue::MapValuesIterator(iterator) => native_map_values_next(iterator), _ => runtime::throw_type_error(\"Method Map Iterator.prototype.next called on incompatible receiver\".into()) }, NativeValue::IteratorIdentity => receiver, NativeValue::NullConstructor(_) => NativeValue::Undefined, NativeValue::BufferConstructor(_) => runtime::throw_error_code(\"js-rust: calling Buffer through a value (deprecated Buffer()) is not ported\".into(), \"JSR1031\"), NativeValue::BufferStatic(index) => native_buffer_static_call(index, args), NativeValue::CollectionIteratorFactory(kind) => native_collection_iterator(receiver, kind), NativeValue::ArrayIteratorFactory => match receiver { value @ NativeValue::ArrayIterator(_) => value, other => native_array_to_dynamic(&other).map(|array| NativeValue::ArrayIterator(runtime::array_iterator_new(&array, runtime::ArrayIteratorKind::Values))).unwrap_or_else(|| runtime::throw_type_error(\"Symbol.iterator called on unsupported receiver\".into())) }, NativeValue::ArrayMutationMethod(unshift) => native_array_mutation_call(receiver, args, unshift), NativeValue::ArrayPredicateMethod(every) => native_array_predicate(receiver, args, every), NativeValue::ArrayDynMethod(method) => native_array_dyn_call(receiver, args, method), NativeValue::ArrayIndexOfMethod => native_array_index_of(receiver, args), NativeValue::ArrayMapMethod => native_array_map(receiver, args), NativeValue::ArrayJoinMethod => native_array_join(receiver, args), NativeValue::StringMethod(method) => match method { 0 => native_string_split(receiver, args), 1 => native_string_starts_with(receiver, args), 2 => native_string_slice(receiver, args), 3..=22 | 29 => native_string_simple(method, receiver, args), 23 => native_string_match(receiver, args), 24 => native_regex_test_call(receiver, args), 25 => native_string_replace_call(receiver, args, false), 26 | 27 => native_promise_method_call(method, receiver, args), 28 => NativeValue::Undefined, 30 => match receiver { NativeValue::String(_) => receiver, _ => runtime::throw_type_error(\"String.prototype.toString requires that \'this\' be a String\".into()) }, _ => unreachable!(\"validated string method\") }, NativeValue::ObjectConstructor => native_ordinary_object_construct(args), NativeValue::ObjectIsPrototypeOf => native_object_is_prototype_of(receiver, args), NativeValue::ObjectToString => native_object_to_string(receiver), NativeValue::ObjectHasOwnProperty => native_object_has_own_property(receiver, args), NativeValue::ErrorPrototypeToString => native_error_prototype_to_string(receiver), NativeValue::TypedArrayToStringTag => native_typed_array_tag(&receiver).map(|tag| NativeValue::String(runtime::string(tag))).unwrap_or(NativeValue::Undefined), NativeValue::FunctionCall => { let this_arg = args.first().cloned().unwrap_or(NativeValue::Undefined); native_value_call_with_this(receiver, this_arg, args.into_iter().skip(1).collect(), name) }, NativeValue::Fetch => native_fetch_call(args), NativeValue::AbortSignalStatic(method) => native_abort_signal_static(method, args), NativeValue::AbortControllerAbort(signal) => { if args.len() > 1 { runtime::throw_type_error(\"AbortController.abort accepts at most one reason\".into()); } let reason = match args.first() { None | Some(NativeValue::Undefined) => native_abort_reason(\"AbortError\", \"This operation was aborted\"), Some(reason) => reason.clone() }; runtime::abort_controller_abort(&signal, reason); NativeValue::Undefined }, NativeValue::BindIntrinsic => native_bind(receiver, args), NativeValue::ArraySpliceMethod => { let Some(array) = native_array_to_dynamic(&receiver) else { runtime::throw_type_error(\"Array.prototype.splice called on unsupported receiver\".into()) }; let start = args.first().map(native_compare_number).unwrap_or(0.0); let delete_count = args.get(1).map(native_compare_number).unwrap_or(if args.is_empty() { 0.0 } else { f64::INFINITY }); NativeValue::Array(runtime::array_splice_with_items(&array, start, delete_count, args.into_iter().skip(2).collect())) }, NativeValue::PromiseStaticMethod(2) => native_promise_all(receiver, args), NativeValue::PromiseStaticMethod(method) => { let promise = runtime::promise_new(); let value = args.get(0).cloned().unwrap_or(NativeValue::Undefined); if method == 1 { let _ = runtime::promise_reject(&promise, runtime::caught_value(value)); } else if let NativeValue::Promise(source) = value { let target = promise.clone(); runtime::promise_then(&source, Box::new(move |outcome| match outcome { Ok(value) => { let _ = runtime::promise_fulfill(&target, value); }, Err(reason) => { let _ = runtime::promise_reject(&target, reason); } })); } else { let _ = runtime::promise_fulfill(&promise, value); } NativeValue::Promise(promise) }, NativeValue::PromiseResolve(promise) => { let value = args.get(0).cloned().unwrap_or(NativeValue::Undefined); let target = promise.clone(); runtime::promise_run_segment(&promise, move || native_promise_settle(&target, value)); NativeValue::Undefined }, NativeValue::PromiseReject(promise) => { let reason = args.get(0).cloned().unwrap_or(NativeValue::Undefined); let _ = runtime::promise_reject(&promise, runtime::caught_value(reason)); NativeValue::Undefined }, NativeValue::ProcessWrite(fd) => { if matches!(receiver, NativeValue::Undefined | NativeValue::Null) { runtime::throw_type_error(\"process stream write requires a receiver\".into()); } let value = args.get(0).cloned().unwrap_or(NativeValue::Undefined); let text = match value { NativeValue::String(text) => text, other => native_value_string(other) }; let written = if fd == 1 { runtime::process_stdout_write(&text) } else { runtime::process_stderr_write(&text) }; NativeValue::Boolean(written) }, NativeValue::ProcessStdinMethod(method) => match method { 0 => { let event = args.get(0).cloned().map(native_value_string).unwrap_or_else(|| runtime::string(\"undefined\")); if event == \"keypress\" { return native_stdin_keypress(args.get(1).cloned().unwrap_or(NativeValue::Undefined), false); } if event != \"data\" { runtime::throw_error_code(\"js-rust: process.stdin only supports data and keypress events\".into(), \"JSR1031\"); } native_stdin_on_data(args.get(1).cloned().unwrap_or(NativeValue::Undefined)) }, 1 => { let event = args.get(0).cloned().map(native_value_string).unwrap_or_else(|| runtime::string(\"undefined\")); if event == \"keypress\" { return native_stdin_keypress(args.get(1).cloned().unwrap_or(NativeValue::Undefined), true); } if event != \"data\" { return native_process_stdin_value(); } native_stdin_remove_data(args.get(1).cloned().unwrap_or(NativeValue::Undefined)) }, 2 => native_stdin_set_raw(matches!(args.first(), Some(NativeValue::Boolean(true)))), 3 => { runtime::stdin_resume(); native_process_stdin_value() }, 4 => { runtime::stdin_pause(); native_process_stdin_value() }, 5 => NativeValue::Boolean(runtime::stdin_is_paused()), _ => unreachable!(\"validated stdin method\") }, NativeValue::Bound(values) => { let target = runtime::array_get(&values, 0.0); let bound_this = runtime::array_get(&values, 1.0); let mut bound_args = (2..runtime::array_len(&values) as usize).map(|index| runtime::array_get(&values, index as f64)).collect::<Vec<_>>(); bound_args.extend(args); native_value_call_with_this(target, bound_this, bound_args, name) },\n");
    out.push_str(r#"
NativeValue::WebConstructor(op @ 80..=106) => native_math_call(op, args),
NativeValue::WebConstructor(op @ 120..=255) => native_standard_call(op, args),
NativeValue::WebConstructor(31) => runtime::native_json_parse(args),
NativeValue::WebConstructor(32) => runtime::native_json_stringify(args),
NativeValue::WebConstructor(33) => runtime::native_json_raw_json(args),
NativeValue::WebConstructor(34) => runtime::native_json_is_raw_json(args),
NativeValue::WebConstructor(118) => NativeValue::String(match args.into_iter().next() {
    None => runtime::string(""),
    Some(NativeValue::Symbol(symbol)) => runtime::symbol_to_string(&symbol).into(),
    Some(value) => native_value_string(value),
}),
NativeValue::WebConstructor(35) => native_regex_exec_call(receiver, args),
NativeValue::WebConstructor(57) => {
    let target = args.first().cloned().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&target) {
        runtime::throw_type_error("Reflect.apply requires a callable target".into());
    }
    let this = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    let argv = args.get(2).unwrap_or(&NativeValue::Undefined);
    if matches!(argv, NativeValue::Null | NativeValue::Undefined) {
        runtime::throw_type_error("CreateListFromArrayLike called on non-object".into());
    }
    native_value_call_with_this(target, this, native_value_apply_arguments(argv), "apply")
}
NativeValue::WebConstructor(38) => native_bind(receiver, args),
NativeValue::WebConstructor(39) => {
    if !native_value_is_function(&receiver) {
        runtime::throw_type_error("Function.prototype.apply requires a function".into());
    }
    let this = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let argv = match args.get(1) {
        None | Some(NativeValue::Undefined | NativeValue::Null) => Vec::new(),
        Some(value) => native_value_apply_arguments(value),
    };
    native_value_call_with_this(receiver, this, argv, "apply")
}
NativeValue::WebConstructor(37) => {
    if !native_value_is_function(&receiver) {
        runtime::throw_type_error("Function.prototype.toString requires that 'this' be a Function".into());
    }
    NativeValue::String(native_function_to_string(&receiver).unwrap_or_else(|| {
        runtime::throw_type_error("Source for this callable is unavailable".into())
    }))
}
NativeValue::WebConstructor(36) => {
    let join = native_value_get(receiver.clone(), runtime::string("join"));
    if native_value_is_function(&join) {
        native_value_call_with_this(join, receiver, Vec::new(), "join")
    } else { native_object_to_string(receiver) }
},
NativeValue::WebConstructor(30) => match args.into_iter().next() {
    Some(NativeValue::String(_)) => runtime::throw_error_code("js-rust: indirect eval of runtime source is not ported".into(), "JSR1031"),
    other => other.unwrap_or(NativeValue::Undefined),
},
NativeValue::WebConstructor(28) => match args.first() {
    Some(NativeValue::Number(n)) => NativeValue::BigInt(runtime::bigint_from_number(*n)),
    Some(NativeValue::Boolean(b)) => NativeValue::BigInt(runtime::bigint_from_bool(*b)),
    Some(NativeValue::String(s)) => NativeValue::BigInt(runtime::bigint_from_string(s)),
    Some(NativeValue::BigInt(n)) => NativeValue::BigInt(n.clone()),
    _ => runtime::throw_type_error("Cannot convert argument to BigInt".into()),
},
NativeValue::WebConstructor(29) => match receiver {
    NativeValue::BigInt(_) => receiver,
    _ => runtime::throw_type_error("Incompatible BigInt receiver".into()),
},
NativeValue::WebConstructor(17) => {
    if matches!(&receiver, NativeValue::Undefined | NativeValue::Null) {
        runtime::throw_type_error("Cannot convert undefined or null to object".into());
    }
    native_ordinary_object_construct(vec![receiver])
}
NativeValue::WebConstructor(18) => native_uint8_from(args),
NativeValue::WebConstructor(19) => match receiver {
    NativeValue::Symbol(symbol) => NativeValue::String(runtime::symbol_to_string(&symbol)),
    _ => runtime::throw_type_error("Symbol.prototype.toString requires a symbol".into()),
},
NativeValue::FrameMethod(frame, method) => native_frame_method(&frame, method),
NativeValue::StackGetter(frames) => native_stack_format(receiver, Some(&frames)),
NativeValue::StackSetter => { native_stack_store(&receiver, args.into_iter().next().unwrap_or(NativeValue::Undefined)); NativeValue::Undefined },
NativeValue::DateMethod(index) => native_date_call(index, receiver, args),
NativeValue::WebConstructor(108) => native_text_decoder_decode(receiver, args),
NativeValue::WebConstructor(107) => {
    if !native_is_text_encoder(&receiver) {
        runtime::throw_type_error("Invalid TextEncoder receiver".into());
    }
    let text = match args.first() {
        None => runtime::string("undefined"),
        Some(value) => native_value_string(value.clone()),
    };
    let Some(destination) = args.get(1).and_then(native_value_bytes) else {
        runtime::throw_type_error("The \"dest\" argument must be an instance of Uint8Array".into());
    };
    native_text_encode_into(&text, &destination)
},
NativeValue::WebConstructor(79) => {
    if !native_is_text_encoder(&receiver) {
        runtime::throw_type_error("Invalid TextEncoder receiver".into());
    }
    let text = match args.first() {
        None | Some(NativeValue::Undefined) => runtime::string(""),
        Some(value) => native_value_string(value.clone()),
    };
    native_bytes_value(runtime::bytes_copy(&runtime::buffer_from_string(&text, &runtime::string("utf8"))))
},
NativeValue::WebConstructor(58) => NativeValue::Boolean(args.first().is_some_and(native_value_is_array)),
NativeValue::WebConstructor(op @ 111..=117) => native_scheduler_call(op, args),
NativeValue::WebConstructor(109) => NativeValue::Boolean(args.first().is_some_and(native_value_is_typed_array)),
NativeValue::WebConstructor(op @ 59..=75) => native_collection_method_call(op, receiver, args),
NativeValue::WebConstructor(op @ 76..=77) => {
    if (op == 76 && (matches!(receiver, NativeValue::Map(_)) || native_value_is_typed_map(&receiver)))
        || (op == 77 && native_value_is_set(&receiver)) {
        native_value_get(receiver, runtime::string("size"))
    } else {
        runtime::throw_type_error("Incompatible collection receiver".into())
    }
},
NativeValue::WebConstructor(op @ 20..=23) => {
    let method = ["has","get","set","delete"][(op-20) as usize];
    native_weak_map_invoke(&receiver, method, &args).unwrap_or_else(|| runtime::throw_type_error("Incompatible WeakMap receiver".into()))
}
NativeValue::WebConstructor(op @ 24..=26) => {
    let method = ["has", "add", "delete"][(op - 24) as usize];
    native_weak_set_invoke(&receiver, method, &args).unwrap_or_else(|| runtime::throw_type_error("Incompatible WeakSet receiver".into()))
},
NativeValue::WebConstructor(27) => match receiver {
    NativeValue::WeakRef(store) => store.with(|data| data.entries.iter().find(|(key,_)| key == "\u{0}target").map(|(_,v)| v.clone()).unwrap_or(NativeValue::Undefined)),
    _ => runtime::throw_type_error("Incompatible WeakRef receiver".into()),
},
NativeValue::WebConstructor(40..=56 | 110) => runtime::throw_type_error("Constructor requires new".into()),
NativeValue::WebConstructor(which @ (15 | 16)) => {
    let arg=args.into_iter().next().unwrap_or(NativeValue::Undefined);
    if which==15 && matches!(arg,NativeValue::Null|NativeValue::Undefined|NativeValue::String(_)|NativeValue::Number(_)|NativeValue::Boolean(_)|NativeValue::Symbol(_)|NativeValue::BigInt(_)){
        runtime::throw_type_error("Reflect.getPrototypeOf called on non-object".into());
    }
    native_value_get_prototype(arg)
},
NativeValue::WebConstructor(which @ (12 | 13)) => {
    let arg = args.into_iter().next().unwrap_or(NativeValue::Undefined);
    if which == 12 && matches!(&arg, NativeValue::Undefined) {
        NativeValue::Symbol(runtime::symbol_new_anonymous())
    } else {
        if matches!(&arg, NativeValue::Symbol(_)) {
            runtime::throw_type_error("Cannot convert a Symbol value to a string".into());
        }
        let text = native_value_string(arg);
        NativeValue::Symbol(if which == 12 {runtime::symbol_new(&text)} else {runtime::symbol_for(&text)})
    }
},
NativeValue::WebConstructor(14) => match args.first() {
    Some(NativeValue::Symbol(s)) => runtime::symbol_key_for(s).map(NativeValue::String).unwrap_or(NativeValue::Undefined),
    _ => runtime::throw_type_error("Symbol.keyFor requires a symbol".into()),
},
"#);
    out.push_str("NativeValue::TimerMethod(method) => { if matches!(receiver, NativeValue::Undefined | NativeValue::Null) { runtime::throw_type_error(\"Invalid timer method receiver\".into()); } /* native timer handles are numeric ids; refresh/unref/ref return the handle */ match (receiver.clone(), method) { (NativeValue::Number(id), 0) => { runtime::timer_refresh(id); receiver } (NativeValue::Number(id), 1) => { runtime::timer_set_ref(id, false); receiver } (NativeValue::Number(id), 2) => { runtime::timer_set_ref(id, true); receiver } (NativeValue::Number(id), _) => NativeValue::Boolean(runtime::timer_has_ref(id)), _ => runtime::throw_error_code(\"js-rust: erased timer method receivers are not supported yet\".into(), \"JSR1031\") } },\n");
    out.push_str(
        "NativeValue::BlobMethod(bytes, method) => native_blob_method(bytes, method, args),\n",
    );
    out.push_str("NativeValue::WritableMethod(source, method) => native_writable_method(*source, method, args),\n");
    out.push_str(
        "NativeValue::FormDataMethod(method) => native_form_data_call(receiver, method, args),\n",
    );
    out.push_str(
        "NativeValue::Deprecated(state) => native_deprecated_call(state, receiver, args),\n",
    );
    let mut better_sqlite = false;
    module.visit_expressions(&mut |value| {
        better_sqlite |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "sqlite.betterConstructorValue");
    });
    if better_sqlite {
        out.push_str("NativeValue::SqliteMethod(owner, method) => native_better_sqlite_call(*owner, method, args),\n");
    } else {
        out.push_str("NativeValue::SqliteMethod(..) => unreachable!(\"better-sqlite3 values require the SQLite support\"),\n");
    }
    out.push_str("NativeValue::FunctionHasInstance => { let value = args.first().cloned().unwrap_or(NativeValue::Undefined); NativeValue::Boolean(native_value_instanceof_ordinary(value, receiver)) },\n");
    out.push_str("NativeValue::WeakRefMethod(store) => store.with(|data| data.entries.iter().find(|(key, _)| key == \"\\u{0}target\").map(|(_, value)| value.clone()).unwrap_or(NativeValue::Undefined)),\n");
    out.push_str("NativeValue::FinalizationRegistryMethod(store, method) => native_finalization_registry_call(store, method, args),\n");
    out.push_str("NativeValue::DebugLog(section, enabled) => { if enabled { let message = native_format(&args, &NativeValue::Undefined); eprintln!(\"{} {}: {}\", section.to_utf8_lossy().to_ascii_uppercase(), std::process::id(), message); } NativeValue::Undefined },\n");
    out.push_str("NativeValue::TracingChannelMethod(handle, method) => native_tracing_channel_call(handle, method, args),\n");
    out.push_str("NativeValue::DiagnosticsChannelMethod(handle, method) => { let callback = args.first().cloned().unwrap_or(NativeValue::Undefined); match method { 0 => { let identity = native_function_properties(&callback).unwrap_or_else(|| runtime::throw_type_error(\"diagnostics_channel subscriber must be a function\".into())).identity(); runtime::diagnostics_chan_subscribe(handle, identity, callback); NativeValue::Undefined }, 1 => { let identity = native_function_properties(&callback).unwrap_or_else(|| runtime::throw_type_error(\"diagnostics_channel subscriber must be a function\".into())).identity(); NativeValue::Boolean(runtime::diagnostics_chan_unsubscribe::<NativeValue>(handle, identity)) }, 2 => { let message = callback; let (channel_name, subscribers) = runtime::diagnostics_snapshot::<NativeValue>(handle); for subscriber in subscribers { let _ = native_value_call(subscriber, vec![message.clone(), NativeValue::String(channel_name.clone())], \"diagnostics_channel subscriber\"); } NativeValue::Undefined }, _ => unreachable!(\"validated diagnostics_channel method\") } },\n");
    out.push_str("NativeValue::SearchParamsMethod(11) => native_search_params_next(receiver), NativeValue::BlockListMethod(method) => native_block_list_call(receiver, method, args), NativeValue::SearchParamsMethod(method) => { let NativeValue::SearchParams(params) = receiver else { runtime::throw_type_error(\"Value of this must be of type URLSearchParams\".into()) }; let arg = |index| args.get(index).cloned().map(native_value_string).unwrap_or_else(|| runtime::string(\"undefined\")); match method { 0 => { runtime::search_params_set(&params, &arg(0), &arg(1)); NativeValue::Undefined }, 1 => NativeValue::String(runtime::search_params_to_string(&params)), 2 => { runtime::search_params_append(&params, &arg(0), &arg(1)); NativeValue::Undefined }, 3 => runtime::search_params_get(&params, &arg(0)).map(NativeValue::String).unwrap_or(NativeValue::Null), 4 => NativeValue::Boolean(runtime::search_params_has(&params, &arg(0))), 5 => { runtime::search_params_delete(&params, &arg(0)); NativeValue::Undefined }, 6 => { runtime::search_params_sort(&params); NativeValue::Undefined }, 7 => NativeValue::Array(runtime::array_new(runtime::array_values(&runtime::search_params_get_all(&params, &arg(0))).into_iter().map(NativeValue::String).collect())), 8..=10 => NativeValue::SearchParamsIterator(params, std::rc::Rc::new(std::cell::Cell::new(0)), method), _ => unreachable!(\"validated URLSearchParams method\") } },\n");
    out.push_str("NativeValue::ChildMethod(child) => { let signal = args.first().cloned().map(native_value_string).unwrap_or_else(|| runtime::string(\"SIGTERM\")); NativeValue::Boolean(runtime::child_kill(&child, &signal)) },\n");
    out.push_str("NativeValue::ChildStreamMethod(stream, method) => native_child_stream_call(stream, method, receiver, args),\n");
    let mut arms = Vec::new();
    for (slot, (kind, method)) in instance_method_slots(module).iter().enumerate() {
        let out = &mut String::new();
        let normal = module
            .method(&module.classes[*kind].name, method)
            .expect("validated instance method target");
        // Agent methods accept any receiver: agent-base calls
        // `https.Agent.prototype.getName` on its own http.Agent subclass.
        if let Some(owner) = normal
            .name
            .strip_prefix("%native_builtin_Http")
            .map(|name| {
                if name.starts_with('s') {
                    "https.Agent"
                } else {
                    "http.Agent"
                }
            })
        {
            arms.push(format!("{slot} => native_http_agent_method({owner:?}, {method:?}, receiver, args.first().cloned().unwrap_or(NativeValue::Undefined)),
"));
            continue;
        }
        let dynamic_name = format!("{}$dynamic", normal.name);
        let target = module.named_function(&dynamic_name).unwrap_or(normal);
        let arguments = target
            .params
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                if target.rest && index + 1 == target.params.len() {
                    let Type::Array { elem } = &parameter.r#type else {
                        unreachable!("validated method rest parameter")
                    };
                    let item = checked(elem, "item.clone()", module);
                    return format!(
                        "runtime::array_new(args.iter().skip({}).map(|item| {item}).collect())",
                        index - 1
                    );
                }
                let value = if index == 0 {
                    "receiver".to_string()
                } else {
                    format!(
                        "args.get({}).cloned().unwrap_or(NativeValue::Undefined)",
                        index - 1
                    )
                };
                checked(&parameter.r#type, &value, module)
            })
            .collect::<Vec<_>>()
            .join(", ");
        let call = format!("{}({arguments})", function_name(&target.name));
        let return_type = target.call_result();
        let result = if return_type == Type::Void {
            format!("{{ {call}; NativeValue::Undefined }}")
        } else {
            boxed(&return_type, &call, module)
        };
        writeln!(out, "{slot} => {result},").unwrap();
        arms.push(std::mem::take(out));
    }
    dispatch_groups(
        out,
        &mut helpers,
        arms,
        "invoke",
        "receiver:NativeValue,args:Vec<NativeValue>)->NativeValue",
        "receiver,args",
    );
    for (descriptor_index, descriptor) in module
        .classes
        .iter()
        .flat_map(|class| &class.symbol_methods)
        .filter(|method| method.function.is_some())
        .enumerate()
    {
        let name = descriptor.function.as_deref().unwrap();
        let target = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("validated native class symbol descriptor function");
        let signature = functions::signature(target);
        let Type::Func { params, ret, .. } = &signature else {
            unreachable!("native symbol descriptor callable")
        };
        let receiver = checked(&params[0], "receiver", module);
        let arguments = params
            .iter()
            .skip(1)
            .enumerate()
            .map(|(index, ty)| {
                checked(
                    ty,
                    &format!("args.get({index}).cloned().unwrap_or(NativeValue::Undefined)"),
                    module,
                )
            })
            .collect::<Vec<_>>();
        let mut call_args = vec![receiver];
        call_args.extend(arguments);
        let closure = functions::closure(name, &[], module);
        let call = format!(
            "call_{}({closure}, {})",
            functions::type_name(&signature, module),
            call_args.join(", ")
        );
        let result = if **ret == Type::Void {
            format!("{{ {call}; NativeValue::Undefined }}")
        } else {
            boxed(ret, &call, module)
        };
        let pattern = if descriptor.getter {
            format!("InstanceSymbolGetter({descriptor_index})")
        } else {
            format!("InstanceSymbolMethod({descriptor_index}, _)")
        };
        writeln!(out, "NativeValue::{pattern} => {result},").unwrap();
    }
    for (i, t) in types.iter().enumerate() {
        if let Type::Classval { class_name } = t {
            let class = module.class(class_name).unwrap();
            if class.runtime {
                writeln!(out, "callee @ NativeValue::V{i}(_) => native_builtin_error_call(&callee, &args).expect(\"builtin Error class\"),").unwrap();
                continue;
            }
            if class_name.starts_with("native_builtin_") {
                // Node's built-in constructors (stream.Readable, EventEmitter)
                // are plain functions that accept `Ctor.call(this, ...)`
                // function-style inheritance.
                if let Some(kind) = classes::stream_class(class_name) {
                    writeln!(out, "NativeValue::V{i}(_) => native_node_stream_initialize({kind:?}, receiver, args),").unwrap();
                    continue;
                }
                if class_name == "native_builtin_EventEmitter" {
                    writeln!(
                        out,
                        "NativeValue::V{i}(_) => native_event_emitter_call(receiver),"
                    )
                    .unwrap();
                    continue;
                }
                writeln!(
                    out,
                    "NativeValue::V{i}(_) => runtime::throw_error_code({:?}.into(), \"JSR1031\"),",
                    format!(
                        "js-rust: calling the native {} constructor without new (function-style inheritance) is not ported",
                        class.js_name
                    )
                )
                .unwrap();
                continue;
            }
            writeln!(
                out,
                "NativeValue::V{i}(_) => runtime::throw_type_error({:?}.into()),",
                format!(
                    "Class constructor {} cannot be invoked without 'new'",
                    class.js_name
                )
            )
            .unwrap();
        }
    }
    out.push_str("_ => runtime::throw_type_error(format!(\"{} is not a function\", name)) } }\n");
    out.push_str(&helpers);
}

fn async_generator_definitions(types: &[Type], module: &Emission<'_>, out: &mut String) {
    out.push_str(
        "fn native_value_is_sync_generator(value: &NativeValue) -> bool { match value {\n",
    );
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Generator { r#async: false, .. }) {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    out.push_str("_ => false, } }\n");
    out.push_str("fn native_value_sync_generator_invoke(value: NativeValue, method: u8, args: Vec<NativeValue>) -> NativeValue { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        let Type::Generator {
            r#async: false,
            yield_type,
            return_type,
            next_type,
        } = ty
        else {
            continue;
        };
        let next = if matches!(**next_type, Type::Void | Type::Undefined) {
            "()".into()
        } else {
            checked(
                next_type,
                "args.first().cloned().unwrap_or(NativeValue::Undefined)",
                module,
            )
        };
        let return_value = if matches!(**return_type, Type::Void | Type::Undefined) {
            "if args.is_empty() { None } else { Some(()) }".into()
        } else {
            format!(
                "args.first().cloned().map(|value| {})",
                checked(return_type, "value", module)
            )
        };
        let yielded = if matches!(**yield_type, Type::Void | Type::Undefined) {
            "{ let _ = value; NativeValue::Undefined }".into()
        } else {
            boxed(yield_type, "value", module)
        };
        let returned = if matches!(**return_type, Type::Void | Type::Undefined) {
            "match value { Some(()) if method == 1 => args.first().cloned().unwrap_or(NativeValue::Undefined), _ => NativeValue::Undefined }".into()
        } else {
            format!(
                "match value {{ Some(value) => {}, None => NativeValue::Undefined }}",
                boxed(return_type, "value", module)
            )
        };
        writeln!(out, "NativeValue::V{index}(generator) => {{ let step = match method {{ 0 => if args.is_empty() {{ runtime::generator_next_without_arg(&generator, {next}) }} else {{ runtime::generator_next(&generator, {next}) }}, 1 => runtime::generator_return(&generator, {return_value}), 2 => runtime::generator_throw(&generator, runtime::caught_value(args.first().cloned().unwrap_or(NativeValue::Undefined))), _ => unreachable!(\"validated generator method\"), }}; match step {{ runtime::GeneratorStep::Yielded(value) => native_iterator_result({yielded}, false), runtime::GeneratorStep::Returned(value) => native_iterator_result({returned}, true), }} }},").unwrap();
    }
    out.push_str("_ => runtime::throw_type_error(\"Generator method called on incompatible receiver\".into()), } }\n");
    out.push_str(
        "fn native_value_is_async_generator(value: &NativeValue) -> bool { match value {\n",
    );
    for (index, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Generator { r#async: true, .. }) {
            writeln!(out, "NativeValue::V{index}(..) => true,").unwrap();
        }
    }
    out.push_str("_ => false, } }\n");
    // `for await` also accepts an ordinary iterable, whose items it awaits.
    out.push_str(
        r#"fn native_value_for_await_sync(value: &NativeValue) -> bool {
    !native_value_is_async_generator(value)
        && native_value_test(&native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator)), "nullish")
}
fn native_value_for_await_iterator(value: NativeValue) -> NativeValue {
    if !native_value_for_await_sync(&value) { return native_value_async_iterator(value); }
    let factory = native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator));
    if !native_value_is_function(&factory) { runtime::throw_type_error("value is not async iterable".into()); }
    native_value_call_with_this(factory, value, vec![], "Symbol.iterator")
}
"#,
    );
    out.push_str("fn native_value_async_iterator(value: NativeValue) -> NativeValue { if native_value_is_async_generator(&value) { return value; } let method = native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator)); native_value_call_with_this(method, value, vec![], \"Symbol.asyncIterator\") }\n");
    out.push_str("fn native_value_async_generator_invoke(value: NativeValue, method: &str, args: Vec<NativeValue>) -> NativeValue { match value {\n");
    for (index, ty) in types.iter().enumerate() {
        let Type::Generator {
            r#async: true,
            yield_type,
            return_type,
            next_type,
        } = ty
        else {
            continue;
        };
        let next_abi = if **next_type == Type::Void {
            &Type::Undefined
        } else {
            next_type
        };
        let return_abi = if **return_type == Type::Void {
            &Type::Undefined
        } else {
            return_type
        };
        let next = checked(
            next_abi,
            "args.first().cloned().unwrap_or(NativeValue::Undefined)",
            module,
        );
        let returned_arg = checked(return_abi, "value", module);
        let yielded = boxed(yield_type, "value", module);
        let returned = if matches!(**return_type, Type::Void | Type::Undefined) {
            "NativeValue::Undefined".into()
        } else {
            format!(
                "match value {{ Some(value) => {}, None => NativeValue::Undefined }}",
                boxed(return_type, "value", module)
            )
        };
        // A `.return(value)` whose generator declares no result still answers
        // with the value, once it is awaited.
        let unit = matches!(**return_type, Type::Void | Type::Undefined);
        let (argument, returned_arg) = if unit {
            ("*argument.borrow_mut() = value;", "()")
        } else {
            ("", returned_arg.as_str())
        };
        let returned = if unit {
            "match value { Some(()) => answer.borrow().clone(), None => NativeValue::Undefined }"
                .into()
        } else {
            returned
        };
        let channel = |ty: &Type| {
            if matches!(ty, Type::Void | Type::Undefined) {
                "()".into()
            } else {
                rust_type(ty.clone(), module)
            }
        };
        let step = format!(
            "runtime::AsyncGeneratorStep<{}, {}>",
            channel(yield_type),
            channel(return_type)
        );
        writeln!(
            out,
            "NativeValue::V{index}(generator) => {{ let answer = std::rc::Rc::new(std::cell::RefCell::new(NativeValue::Undefined)); let argument = answer.clone(); let convert = move |step: {step}| match step {{ runtime::AsyncGeneratorStep::Yielded(value) => native_iterator_result({yielded}, false), runtime::AsyncGeneratorStep::Returned(value) => native_iterator_result({returned}, true) }}; NativeValue::Promise(match method {{ \"next\" => runtime::async_generator_next(&generator, {next}, convert), \"return\" => match args.first().cloned() {{ None => runtime::async_generator_return(&generator, None, convert), Some(value) => runtime::async_generator_return_awaited(&generator, move || native_promise_resolved(value), move |value: NativeValue| {{ {argument} {returned_arg} }}, convert) }}, \"throw\" => runtime::async_generator_throw(&generator, runtime::caught_value(args.first().cloned().unwrap_or(NativeValue::Undefined)), convert), _ => runtime::throw_type_error(format!(\"AsyncGenerator.{{}} is not a function\", method)) }}) }},"
        )
        .unwrap();
    }
    out.push_str("_ => runtime::throw_type_error(\"js-rust: async generator invocation requires an async generator\".into()), } }\n");
    out.push_str(include_str!("async_iteration_support.rs"));
    out.push_str("fn native_iterator_result(value: NativeValue, done: bool) -> NativeValue { NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::string(\"value\"), value), (runtime::string(\"done\"), NativeValue::Boolean(done))], hash_index: NativeHashIndex::default() })) }\n");
}

fn own_key_definitions(types: &[Type], module: &Emission<'_>, out: &mut String) {
    let mut helpers = String::new();
    out.push_str("fn native_instance_property_delete(value: &NativeValue, key: &runtime::JsString) -> Option<bool> {\n");
    if module.classes.is_empty() {
        out.push_str("let _ = (value, key); None\n");
    } else {
        out.push_str("let NativeValue::Instance(object) = value else { return None }; if !native_getter_delete(value, key) { return Some(false); } let kind = object.with(|instance| instance.kind); match kind {\n");
        let mut arms = Vec::new();
        for (index, class) in module.classes.iter().enumerate() {
            let out = &mut String::new();
            let fields = class
                .fields
                .iter()
                .skip(module.class_header_len(class))
                .filter(|field| !field.name.starts_with('%'))
                .collect::<Vec<_>>();
            if fields.is_empty() {
                arms.push(format!("{index} => {{}}\n"));
                continue;
            }
            writeln!(out, "{index} => match key.well_formed_utf8() {{").unwrap();
            for field in fields {
                let rust_name = field_name(&field.name);
                writeln!(out, "Some({:?}) => object.with_mut(|instance| match &mut instance.fields {{ NativeInstanceFields::C{index}(fields) => fields.{rust_name} = None, _ => unreachable!(\"validated instance kind\"), }}),", field.name).unwrap();
            }
            out.push_str("_ => {} },\n");
            arms.push(std::mem::take(out));
        }
        dispatch_groups(
            out,
            &mut helpers,
            arms,
            "delete",
            "object:&runtime::Gc<NativeInstance>,key:&runtime::JsString)",
            "object,key",
        );
        out.push_str("_ => unreachable!(\"validated native instance kind\"), }\nobject.with_mut(|instance| instance.own_keys.retain(|existing| existing != key)); Some(true)\n");
    }
    out.push_str("}\n");
    out.push_str("fn native_instance_property_set(value: &NativeValue, key: &runtime::JsString, field: &NativeValue) -> bool {\n");
    if !module.classes.is_empty() {
        let setters = module
            .functions
            .iter()
            .filter(|f| f.name.contains(".set:") && f.params.len() == 2)
            .map(|f| (f.name.as_str(), f))
            .collect::<std::collections::HashMap<_, _>>();
        out.push_str("let NativeValue::Instance(object) = value else { return false }; if key == \"constructor\" { return native_define_ordinary_data_descriptor(value, key, runtime::DataDescriptor { value: Some(field.clone()), writable: Some(true), enumerable: Some(true), configurable: Some(true) }); } if !key.is_well_formed() { runtime::throw_type_error(\"js-rust: unrepresented instance property write\".into()); } let kind = object.with(|instance| instance.kind); match kind {\n");
        let mut arms = Vec::new();
        for (index, class) in module.classes.iter().enumerate() {
            let out = &mut String::new();
            writeln!(out, "{index} => match key.well_formed_utf8().unwrap_or_else(|| unreachable!(\"checked property key\")) {{").unwrap();
            for field in class
                .fields
                .iter()
                .filter(|field| !field.name.starts_with('%'))
            {
                let value = checked(&field.r#type, "field.clone()", module);
                writeln!(
                    out,
                    "{:?} => {{ instance_set_{index}_{}(object.clone(), {value}); true }},",
                    field.name,
                    field_name(&field.name)
                )
                .unwrap();
            }
            // Resolve the nearest descriptor and preserve the original
            // receiver. An own field shadows a prototype setter.
            if !setters.is_empty() {
                let mut owner = Some(class);
                let mut seen = class
                    .fields
                    .iter()
                    .map(|field| &field.name)
                    .collect::<std::collections::HashSet<_>>();
                while let Some(current) = owner {
                    for method in &current.method_names {
                        if !seen.insert(method) {
                            continue;
                        }
                        let name = format!("%{}.set:{method}", current.name);
                        if let Some(setter) = setters.get(name.as_str()) {
                            let receiver = checked(
                                &setter.params[0].r#type,
                                "NativeValue::Instance(object.clone())",
                                module,
                            );
                            let value = checked(&setter.params[1].r#type, "field.clone()", module);
                            let call = function_name(&name);
                            writeln!(
                                out,
                                "{method:?} => {{ {call}({receiver}, {value}); true }},"
                            )
                            .unwrap();
                        }
                    }
                    owner = current.base.as_deref().and_then(|base| module.class(base));
                }
            }
            out.push_str("_ => native_instance_define_member(object, key, field), },\n");
            arms.push(std::mem::take(out));
        }
        helpers.push_str("fn native_instance_define_member(object: &runtime::Gc<NativeInstance>, key: &runtime::JsString, field: &NativeValue) -> bool { if native_stream_property_set(&NativeValue::Instance(object.clone()), key, field) { true } else if object.with(|instance| instance.error.is_some()) { object.with_mut(|instance| js_data_set(&mut instance.error.as_mut().expect(\"validated Error receiver\").own, key.clone(), field.clone())); true } else { let defined = native_define_ordinary_data_descriptor(&NativeValue::Instance(object.clone()), key, runtime::DataDescriptor { value: Some(field.clone()), writable: Some(true), enumerable: Some(true), configurable: Some(true) }); if defined { object.with_mut(|instance| if !instance.own_keys.contains(key) { instance.own_keys.push(key.clone()); }); } defined } }\n");
        dispatch_groups(
            out,
            &mut helpers,
            arms,
            "set",
            "object:&runtime::Gc<NativeInstance>,key:&runtime::JsString,field:&NativeValue)->bool",
            "object,key,field",
        );
        out.push_str("_ => unreachable!(\"validated native instance kind\") }\n");
    } else {
        out.push_str("let _ = (value, key, field); false\n");
    }
    out.push_str("}\n");
    out.push_str(&helpers);
    out.push_str("fn native_bytes_property_key(value: &NativeValue) -> Option<runtime::WeakKey> { match value {\n");
    for (i, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(
                out,
                "NativeValue::V{i}(bytes) => Some(runtime::WeakKey::new(bytes)),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None, } }\n");
    out.push_str(
        "fn native_instance_method_metadata(slot: usize) -> (&'static str, usize) { match slot {\n",
    );
    for (slot, (class, name)) in instance_method_slots(module).iter().enumerate() {
        let method = module
            .method(&module.classes[*class].name, name)
            .expect("erased method slot");
        // The receiver is the first native parameter.
        let (name, length) = module.function_names.get(&method.name).map_or_else(
            || (name.as_str(), method.params.len().saturating_sub(1)),
            |metadata| (metadata.name.as_str(), metadata.length),
        );
        writeln!(out, "{slot} => ({name:?}, {length}),").unwrap();
    }
    out.push_str("_ => (\"\", 0),\n} }\n");
    out.push_str("fn native_instance_method_source(slot: usize) -> Option<&'static str> { native_function_source(match slot { ");
    for (slot, (class, name)) in instance_method_slots(module).iter().enumerate() {
        let method = module
            .method(&module.classes[*class].name, name)
            .expect("erased method slot");
        write!(out, "{slot} => {}, ", module.function_index(&method.name)).unwrap();
    }
    out.push_str("_ => return None }) } ");
    out.push_str(r#"thread_local! { static INSTANCE_METHOD_PROPERTIES: std::cell::RefCell<std::collections::HashMap<(usize, usize), runtime::Gc<NativeRecordData>>> = std::cell::RefCell::new(std::collections::HashMap::new()); }
fn native_instance_method_properties(slot: usize, class: usize) -> runtime::Gc<NativeRecordData> {
    if let Some(store) = INSTANCE_METHOD_PROPERTIES.with(|slots| slots.borrow().get(&(slot, class)).cloned()) {
        return store;
    }
    let store = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() });
    let (name, length) = native_instance_method_metadata(slot);
    for (key, value) in [("length", NativeValue::Number(length as f64)), ("name", NativeValue::String(runtime::string(name)))] {
        native_define_ordinary_data_descriptor(&NativeValue::Object(store.clone()), &runtime::string(key), runtime::DataDescriptor {
            value: Some(value), writable: Some(false), enumerable: Some(false), configurable: Some(true),
        });
    }
    INSTANCE_METHOD_PROPERTIES.with(|slots| slots.borrow_mut().insert((slot, class), store.clone()));
    store
}
fn clear_native_instance_method_properties() { INSTANCE_METHOD_PROPERTIES.with(|slots| slots.borrow_mut().clear()); }
"#);
    out.push_str("fn native_function_properties(value: &NativeValue) -> Option<runtime::Gc<NativeRecordData>> { match value { NativeValue::Host(owner, name) => Some(native_host_properties(owner, name)), NativeValue::InstanceMethod(slot, class) => Some(native_instance_method_properties(*slot, *class)), NativeValue::Callable(function) => function.with(|function| function.properties.clone()), NativeValue::Bound(bound) => Some(native_bound_properties(bound)), NativeValue::NullConstructor(store) => Some(store.clone()), NativeValue::BufferConstructor(store) => Some(store.clone()),\n");
    for (i, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { .. }) {
            writeln!(
                out,
                "NativeValue::V{i}(class) => Some(native_class_properties(*class)),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None, } }\n");
    // Map and Set entries live in internal slots, not in own properties.
    out.push_str("fn native_value_own_keys(value: &NativeValue) -> Vec<runtime::JsString> { let mut keys = match value { NativeValue::Regex(regex) => native_value_own_keys(native_regex_properties(regex)), NativeValue::Zlib(zlib) => native_zlib_own_keys(zlib), NativeValue::Bound(bound) => native_bound_properties(bound).with(|data| data.entries.iter().map(|(key,_)| key.clone()).collect()), NativeValue::Callable(function) => function.with(|function| function.properties.as_ref().expect(\"js-rust: cleared callable properties\").with(|data| data.entries.iter().map(|(key,_)| key.clone()).filter(|key| *key != \"prototype\").collect())), NativeValue::RawJson(_) => vec![runtime::string(\"rawJSON\")], NativeValue::Promise(promise) => native_promise_keys(promise), NativeValue::Record(_,object) => object.with(|o| o.entries.iter().map(|(k,_)| k.clone()).collect()), NativeValue::Object(object) => object.with(|o| o.entries.iter().map(|(k,_)| k.clone()).collect()), NativeValue::BufferConstructor(store) => return native_value_own_keys(&NativeValue::Object(store.clone())), NativeValue::Array(array) => native_array_index_keys(array), NativeValue::ArrayBuffer(_) | NativeValue::Date(_) | NativeValue::Url(_) | NativeValue::HttpResponse(_) | NativeValue::FetchRequest(_) | NativeValue::Headers(_) => Vec::new(),\n");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => native_instance_own_keys(object),\n");
    }
    out.push_str(
        "NativeValue::Map(_) => Vec::new(),
",
    );
    for (i, ty) in types.iter().enumerate() {
        if (matches!(ty, Type::Map { .. } | Type::Set { .. }) && specialized(ty, module))
            || matches!(ty, Type::Generator { .. })
        {
            writeln!(out, "NativeValue::V{i}(_) => Vec::new(),").unwrap();
        }
        if matches!(ty, Type::Classval { .. }) {
            writeln!(out, "NativeValue::V{i}(class) => native_class_properties(*class).with(|data| data.entries.iter().map(|(key,_)| key.clone()).filter(|key| *key != \"prototype\").collect()),").unwrap();
        }
        if matches!(ty, Type::Array { elem } if **elem != Type::Dyn) {
            writeln!(
                out,
                "NativeValue::V{i}(array) => native_array_index_keys(array),"
            )
            .unwrap();
        }
        if matches!(ty, Type::Bytes { .. }) {
            writeln!(out, "NativeValue::V{i}(bytes) => {{ let mut keys = native_index_keys(runtime::bytes_len(bytes) as usize); let owner = runtime::WeakKey::new(bytes); if runtime::weak_map_has::<NativeValue>(&owner, &owner) {{ keys.push(runtime::string(\"undefined\")); }} keys.extend(native_bytes_expando_keys(bytes)); keys }},").unwrap();
        }
        if let Type::Record { shape_id } = ty {
            let record = &module.records[*shape_id];
            if record_storage::shared(record, module) {
                continue;
            }
            let keys = if record.index_value.is_some() {
                "o.overflow.iter().map(|(k,_)| k.clone()).collect()"
            } else if record.tuple {
                "o.source.as_ref().map(native_array_index_keys).unwrap_or_else(|| o.own_keys.clone())"
            } else {
                "o.own_keys.clone()"
            };
            writeln!(out, "NativeValue::V{i}(object) => object.with(|o| {keys}),").unwrap();
        }
    }
    out.push_str("NativeValue::InstanceMethod(slot, class) => native_value_own_keys(&NativeValue::Object(native_instance_method_properties(*slot, *class))),\n");
    // These objects keep their state in internal slots.
    out.push_str("NativeValue::FormData(_) | NativeValue::FormDataIterator(..) | NativeValue::SearchParams(_) | NativeValue::SearchParamsIterator(..) | NativeValue::BlockList(_) | NativeValue::MapValuesIterator(_) | NativeValue::ArrayIterator(_) | NativeValue::AbortSignal(_) => Vec::new(),\n");
    out.push_str(
        "NativeValue::Proxy(proxy) => native_proxy_own_keys(proxy),
",
    );
    out.push_str("_ => runtime::throw_type_error(\"js-rust: own-key reflection requires a native data record\".into()) }; for key in native_getter_own_keys(value) { if !keys.contains(&key) { keys.push(key); } }\n");
    // The backing bytes are an internal slot, even when the view is erased.
    out.push_str("if native_value_is_data_view(value) { keys.retain(|key| key != NATIVE_DATA_VIEW_STORAGE); } keys }\n");
    out.push_str("fn native_data_symbol_keys(table: &Option<runtime::DataPropertyTable<NativeValue>>) -> Vec<runtime::JsSymbol> { table.as_ref().map(|table| table.own_keys(false).into_iter().filter_map(|key| match key { runtime::PropertyKey::Symbol(symbol) => Some(symbol), runtime::PropertyKey::String(_) => None }).collect()).unwrap_or_default() }\n");
    out.push_str("fn native_value_own_symbols(value: &NativeValue) -> Vec<runtime::JsSymbol> { if let Some(properties) = native_function_properties(value) { return properties.with(|data| native_data_symbol_keys(&data.symbol_properties)); } match value { NativeValue::Record(_, object) | NativeValue::Object(object) => object.with(|data| native_data_symbol_keys(&data.symbol_properties)),\n");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => object.with(|data| native_data_symbol_keys(&data.symbol_properties)),\n");
    }
    out.push_str("_ => Vec::new(), } }\n");
    out.push_str("fn native_value_own_symbol_property(value: &NativeValue, key: &runtime::JsSymbol) -> Option<runtime::DataProperty<NativeValue>> { if let Some(properties) = native_function_properties(value) { return properties.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key.clone())).cloned())); } match value { NativeValue::Record(_, object) | NativeValue::Object(object) => object.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key.clone())).cloned())),\n");
    if !module.classes.is_empty() {
        out.push_str("NativeValue::Instance(object) => object.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key.clone())).cloned())),\n");
    }
    out.push_str("_ => None, } }\n");
    out.push_str("fn native_reflect_own_keys(value: NativeValue) -> runtime::JsArray<NativeValue> { let mut keys = native_value_own_keys(&value); if native_value_is_array(&value) && !keys.iter().any(|key| key == \"length\") { let at = keys.iter().position(|key| key.parse::<u32>().ok().filter(|index| *index != u32::MAX && *key == index.to_string()).is_none()).unwrap_or(keys.len()); keys.insert(at, runtime::string(\"length\")); } if native_array_own_descriptor(&value, &runtime::string(\"raw\")).is_some() && !keys.iter().any(|key| key == \"raw\") { keys.push(runtime::string(\"raw\")); } keys.sort_by_key(|key| key.parse::<u32>().ok().filter(|index| *index != u32::MAX && *key == index.to_string()).map(|index| (0, index)).unwrap_or((1, 0))); let mut result = keys.into_iter().map(NativeValue::String).collect::<Vec<_>>(); result.extend(native_value_own_symbols(&value).into_iter().map(NativeValue::Symbol)); runtime::array_new(result) }\n");
    out.push_str(&byte_subclass_guards(
        module,
        include_str!("value_properties_support.rs"),
    ));
    out.push_str(include_str!("standard_statics_support.rs"));
    out.push_str(include_str!("error_prototype_support.rs"));
    out.push_str(include_str!("value_presence_support.rs"));
    // Whether a class instance defines `key` itself or through its class
    // chain (not the Object.prototype defaults): ToPrimitive's lookups.
    if module.classes.is_empty() {
        out.push_str(
            "fn native_instance_enumerable_prototype(_: &NativeValue) -> Option<NativeValue> { None }
fn native_instance_defines(_: &NativeValue, _: &runtime::JsString) -> bool { false }
",
        );
    } else {
        out.push_str(include_str!("function_base_support.rs"));
        out.push_str("fn native_instance_defines(value: &NativeValue, key: &runtime::JsString) -> bool { match value { NativeValue::Instance(object) => native_value_has_own(value.clone(), key.clone()) || native_instance_has_method(object, key) || native_class_inherits_foreign(object.with(|data| data.class), key), _ => false } }
");
    }
    if !module.classes.is_empty() {
        out.push_str("fn native_instance_has_method(object: &runtime::Gc<NativeInstance>, key: &runtime::JsString) -> bool { let Some(key) = key.well_formed_utf8() else { return false; }; match object.with(|object| object.kind) {\n");
        for (index, class) in module.classes.iter().enumerate() {
            let mut names = std::collections::BTreeSet::new();
            let mut current = Some(class);
            while let Some(owner) = current {
                names.extend(owner.method_names.iter().cloned());
                current = owner.base.as_deref().and_then(|base| module.class(base));
            }
            let pattern = names
                .into_iter()
                .map(|name| format!("{name:?}"))
                .collect::<Vec<_>>()
                .join(" | ");
            if pattern.is_empty() {
                writeln!(out, "{index} => false,").unwrap();
            } else {
                writeln!(out, "{index} => matches!(key, {pattern}),").unwrap();
            }
        }
        out.push_str("_ => false, } }\n");
    }
    // Indexed records retain their own storage layout. Membership reads its
    // live overflow keys without narrowing or reading a possibly absent value.
    out.push_str("fn native_value_has_key(value: NativeValue, key: runtime::JsString) -> bool { ");
    out.push_str("if matches!(&value, NativeValue::Proxy(_)) { return native_reflect_has(value, NativeValue::String(key)); }\n");
    out.push_str("if native_value_is_function(&value) { return native_function_has_key(&value, &key); } if native_value_is_sync_generator(&value) || native_value_is_async_generator(&value) { return matches!(key.well_formed_utf8(), Some(\"next\" | \"return\" | \"throw\")) || native_object_prototype_has_key(&key); } match &value { NativeValue::FormDataIterator(..) | NativeValue::SearchParamsIterator(..) => key == \"next\" || native_object_prototype_has_key(&key), NativeValue::BlockList(_) => native_block_list_key(&key) || native_object_prototype_has_key(&key), NativeValue::SearchParams(_) => matches!(key.well_formed_utf8(), Some(\"append\"|\"set\"|\"get\"|\"getAll\"|\"has\"|\"delete\"|\"sort\"|\"entries\"|\"keys\"|\"values\"|\"size\"|\"toString\")) || native_object_prototype_has_key(&key), NativeValue::FormData(_) => matches!(key.well_formed_utf8(), Some(\"append\"|\"set\"|\"get\"|\"getAll\"|\"has\"|\"delete\"|\"entries\"|\"keys\"|\"values\"|\"forEach\")) || native_object_prototype_has_key(&key), NativeValue::ArrayIterator(_) => key == \"next\" || native_object_prototype_has_key(&key), NativeValue::MapValuesIterator(_) => key == \"next\" || native_object_prototype_has_key(&key), NativeValue::Object(object) | NativeValue::Record(_, object) => native_value_has_own(value.clone(), key.clone()) || native_instance_prototype(object).is_some_and(|prototype| native_value_has_key(prototype, key.clone())) || (!object.with(|data| data.null_prototype) && native_object_prototype_has_key(&key)), NativeValue::RawJson(_) => key == \"rawJSON\", NativeValue::Url(_) => matches!(key.well_formed_utf8(), Some(\"href\" | \"origin\" | \"protocol\" | \"username\" | \"password\" | \"host\" | \"hostname\" | \"port\" | \"pathname\" | \"search\" | \"hash\")),\n");
    if !module.classes.is_empty() {
        // Every error carries a stack and inherits name and message from
        // `Error.prototype`, whether or not anything has read that object.
        out.push_str("NativeValue::Instance(object) => native_value_has_own(value.clone(), key.clone()) || object.with(|data| data.error.is_some()) && (key == \"name\" || key == \"message\" || key == \"stack\") || native_instance_has_method(object, &key) || native_stream_property(&value, &key).is_some() || native_class_inherits_foreign(object.with(|data| data.class), &key) || object.with(|data| native_class_get(data.class, &key).is_some()) || native_object_prototype_has_key(&key),\n");
    }
    for (i, ty) in types.iter().enumerate() {
        if matches!(ty, Type::Classval { .. }) {
            writeln!(out, "NativeValue::V{i}(class) => {{ native_function_data_key(&key); native_class_get(*class, &key).is_some() || native_class_function_static(*class, &key).is_some() || native_class_stream_static(*class, &key).is_some() }},").unwrap();
        }
        if let Type::Record { shape_id } = ty
            && !module.records[*shape_id].tuple
            && !record_storage::shared(&module.records[*shape_id], module)
        {
            writeln!(out, "NativeValue::V{i}(..) => native_value_has_own(value.clone(), key.clone()) || native_object_prototype_has_key(&key),").unwrap();
        }
        if let Type::Bytes { elem } = ty {
            let buffer = if elem == "u8" {
                "runtime::bytes_is_buffer(bytes)"
            } else {
                "false"
            };
            writeln!(out, "NativeValue::V{i}(bytes) => native_value_has_own(value.clone(), key.clone()) || native_bytes_prototype_has_key(&key, {buffer}),").unwrap();
        }
    }
    out.push_str("array if native_value_is_array(array) => native_value_has_own(value.clone(), key.clone()) || native_array_prototype_has_key(&key),
");
    out.push_str("_ => runtime::throw_type_error(\"js-rust: in operator requires a native data record; exotic prototype presence is not ported\".into()) } }\n");
    // Stable sorting leaves non-index string keys in insertion order. 2^32-1
    // and noncanonical numeric spellings are ordinary string keys.
    // ToObject/enumerability belongs to Object.keys, not the internal own-key
    // reader shared with hasOwn, JSON and process environment validation.
    // The enumerable properties of a list beside its elements.
    out.push_str("fn native_value_extra_keys(value: &NativeValue) -> Vec<runtime::JsString> { let mut keys = match value { NativeValue::Array(array) => runtime::array_property_keys(array),\n");
    for (index, ty) in types.iter().enumerate() {
        match ty {
            Type::Array { elem } if **elem != Type::Dyn => {
                writeln!(
                    out,
                    "NativeValue::V{index}(array) => runtime::array_property_keys(array),"
                )
                .unwrap();
            }
            Type::Bytes { .. } => {
                writeln!(
                    out,
                    "NativeValue::V{index}(bytes) => native_bytes_expando_keys(bytes),"
                )
                .unwrap();
            }
            _ => {}
        }
    }
    out.push_str("_ => Vec::new() }; for key in native_getter_own_keys(value) { if key.parse::<u32>().is_err() && !keys.contains(&key) { keys.push(key); } } keys.retain(|key| native_getter_enumerable(value, key)); keys }\n");
    out.push_str("fn native_value_keys(value: NativeValue) -> NativeValue { let mut keys = match &value { NativeValue::Undefined | NativeValue::Null => runtime::throw_type_error(\"Cannot convert undefined or null to object\".into()), NativeValue::BigInt(_) | NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::Symbol(_) => Vec::new(), NativeValue::String(text) => native_index_keys(text.unit_len()), NativeValue::Array(array) if !runtime::array_was_weak_key(array) => native_array_index_keys(array),\n");
    for (index, ty) in types.iter().enumerate() {
        let keys = match ty {
            Type::Array { elem } if **elem != Type::Dyn => "native_array_index_keys(array)",
            _ => continue,
        };
        writeln!(
            out,
            "NativeValue::V{index}(array) if !runtime::array_was_weak_key(array) => {keys},"
        )
        .unwrap();
    }
    out.push_str("_ => native_value_own_keys(&value) }; keys.retain(|key| native_getter_enumerable(&value, key)); keys.sort_by_key(|key| key.parse::<u32>().ok().filter(|i| *i != u32::MAX && *key == i.to_string()).map(|i| (0, i)).unwrap_or((1, 0))); NativeValue::Array(runtime::array_new(keys.into_iter().map(NativeValue::String).collect())) }\n");
}

pub(super) fn expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    if let Some(data) = literal_data::expression(value) {
        return Some(data);
    }
    Some(match value {
        Expr::LibCall { r#fn, args, .. } if r#fn == "sqlite.open.node" => format!(
            "native_node_sqlite_open({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "sqlite.statementRun" => format!(
            "native_sqlite_run({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "sqlite.statementAll" => format!(
            "native_sqlite_rows({}, {}, 0)",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "sqlite.statementGet" => format!(
            "native_sqlite_rows({}, {}, 1)",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "sqlite.statementIterate" => format!(
            "native_sqlite_rows({}, {}, 0)",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn.starts_with("class.symbolDefine:") => {
            let name = r#fn.trim_start_matches("class.symbolDefine:");
            let (slot, descriptor) = module
                .classes
                .iter()
                .flat_map(|class| &class.symbol_methods)
                .filter(|method| method.function.is_some())
                .enumerate()
                .find(|(_, method)| method.function.as_deref() == Some(name))
                .expect("validated native class symbol descriptor");
            let class = expr(&args[0], function, module);
            let key = expr(&args[1], function, module);
            if descriptor.getter {
                format!(
                    "native_class_symbol_define({class}, {key}, NativeValue::InstanceSymbolGetter({slot}))"
                )
            } else {
                // Evaluate the computed key once. Its description supplies the
                // method name, while the descriptor slot retains its identity.
                format!(
                    "{{ let (sc_class, sc_key) = ({class}, {key}); native_class_symbol_define(sc_class, sc_key.clone(), NativeValue::InstanceSymbolMethod({slot}, sc_key)) }}"
                )
            }
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "function.precompiled" => {
            if module.generated.is_empty() {
                "NativeValue::Undefined".into()
            } else {
                format!("native_precompiled({})", expr(&args[0], function, module))
            }
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "function.prototype" => format!(
            "native_function_prototype({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.prototypeSet" => format!(
            "native_class_prototype_set({}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.prototypeGet" => {
            let mut fallback = String::from("NativeValue::Undefined");
            if let Type::Classval { class_name } = args[0].ty()
                && let Expr::StrLit { value: key, .. } = &args[1]
                && let Some(method) = module.method(&class_name, key)
                && let Some(layout) = module.classes.iter().position(|c| c.name == class_name)
                && let Some(slot) = instance_method_slots(module).iter().position(|(kind, name)| {
                    module.method(&module.classes[*kind].name, name)
                        .is_some_and(|candidate| candidate.name == method.name)
                })
            {
                let owner = instance_method_owner(module, layout, key);
                fallback = format!("native_method_read(class, {owner}, {slot}, &key)");
            }
            let class = expr(&args[0], function, module);
            let key = expr(&args[1], function, module);
            format!("{{ let class = {class}; let key = {key}; native_class_prototype_get(class, &key).unwrap_or_else(|| {fallback}) }}")
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.valueOrSubclass" => {
            let Expr::StrLit { value: name, .. } = &args[1] else {
                unreachable!("validated class heritage selection")
            };
            let layout = module
                .classes
                .iter()
                .position(|class| class.name == *name)
                .expect("validated class heritage selection");
            format!(
                "{{ let value = {}; native_value_class(&value).filter(|class| {{ let mut current = Some(*class); while let Some(candidate) = current {{ if native_class_layout(candidate) == {layout} {{ return true; }} current = native_class_parent(candidate); }} false }}).unwrap_or_else(|| runtime::throw_type_error(\"Class extends value is not a constructor or null\".into())) }}",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "string.fromUnits" => {
            let [Expr::StrLit { value, .. }] = args.as_slice() else {
                unreachable!("validated UTF-16 string literal");
            };
            let units = (0..value.len())
                .step_by(4)
                .map(|start| format!("0x{}", &value[start..start + 4]))
                .collect::<Vec<_>>()
                .join(", ");
            format!("runtime::string_from_utf16(&[{units}])")
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.extendFunction" => format!(
            "native_class_extend_function({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.superFunction" => format!(
            "native_class_super_function({}, runtime::array_values(&{}))",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.superMember" => format!(
            "native_class_super_member({}, &{}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.setParent" => format!(
            "native_class_set_parent({}, {})",
            expr(&args[0], function, module), expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.staticSymbolDefine" => {
            format!(
                "native_class_static_symbol_define({}, {}, {})",
                expr(&args[0], function, module),
                expr(&args[1], function, module),
                expr(&args[2], function, module),
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "fetch.responseFromStream" => format!(
            "{{ let stream = {}; match stream {{ NativeValue::WebBytesStream(stream) => NativeValue::HttpResponse(runtime::fetch_response_new_stream(&stream, |bytes| bytes)), _ => runtime::throw_type_error(\"Response body must be a native ReadableStream of bytes\".into()), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "fetch.requestNew" => format!(
            "native_request_new({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "fetch.responseNew" => format!(
            "native_response_new({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "fetch.headersNew" => {
            format!("native_headers_new({})", expr(&args[0], function, module))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "web.textDecoderLabel" => {
            format!("native_text_decoder_label({})", expr(&args[0], function, module))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "web.transformStreamNew" => {
            let source = args.first().map(|arg| expr(arg, function, module))
                .unwrap_or_else(|| "NativeValue::Undefined".into());
            format!("native_transform_stream_new({source})")
        }
        Expr::LibCall { r#fn, .. } if r#fn == "web.textDecoderStreamNew" => {
            "NativeValue::TextDecoderStream(runtime::text_decoder_new())".into()
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "web.readableStreamNew" => {
            format!(
                "native_readable_stream_new({}, {})",
                expr(&args[0], function, module),
                args.get(1).map(|limit| expr(limit, function, module)).unwrap_or_else(|| "1.0".into())
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "util.isDeepStrictEqual" => format!(
            "native_deep_strict_equal({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "util.promisify" => format!(
            "native_util_promisify({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. }
            if matches!(
                r#fn.as_str(),
                "utilTypes.isArrayBuffer" | "utilTypes.isAnyArrayBuffer"
            ) =>
        {
            format!(
                "matches!(&({}), NativeValue::ArrayBuffer(_))",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. }
            if matches!(
                r#fn.as_str(),
                "utilTypes.isTypedArray" | "utilTypes.isArrayBufferView"
            ) =>
        {
            format!(
                "native_value_is_typed_array(&({}))",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isUint8Array" => format!(
            "native_value_is_u8_array(&({}))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "arrayBuffer.isView" => format!(
            "native_value_is_typed_array(&({}))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "arrayBuffer.u8View" => format!(
            "{{ let value = {}; match value {{ NativeValue::ArrayBuffer(bytes) => runtime::data_view_new(&bytes, {}, {}, {}), _ => runtime::throw_type_error(\"First argument to Uint8Array must be an ArrayBuffer\".into()), }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.callableOrThrow" => format!(
            "{{ let value = {}; if !native_value_is_function(&value) {{ runtime::throw_type_error(format!(\"{{}} is not a function\", ({}).to_utf8_lossy())); }} value }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.iterableToArray" => format!(
            "native_value_iterable_drained({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.arrayFrom" => format!(
            "native_array_from_dynamic({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "stream.legacyPrototype" => {
            "native_legacy_stream_prototype()".into()
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "stream.legacyInit" => format!(
            "native_legacy_stream_init({})",
            expr(&args[0], function, module)
        ),
        // The namespace object is built once per module, on first use.
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.cachedNamespace" => format!(
            "native_cached_namespace({}, || {}, || {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.moduleConstant"
            && let [Expr::StrLit { value: name, .. }, Expr::StrLit { value: member, .. }] = args.as_slice() =>
        {
            format!("native_node_module_member({name:?}, {member:?})")
        }
        Expr::LibCall { r#fn, .. } if r#fn == "sqlite.betterConstructorValue" => {
            "NativeValue::SqliteMethod(Box::new(NativeValue::Undefined), 0)".into()
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "sqlite.betterOpen" => format!(
            "native_better_sqlite_open(vec![{}])",
            args.iter().map(|arg| expr(arg, function, module)).collect::<Vec<_>>().join(", ")
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "events.getMaxListeners" => format!(
            "{{ let value = {}; match value {{ NativeValue::AbortSignal(signal) | NativeValue::AbortControllerAbort(signal) => runtime::abort_signal_max_listeners(&signal), _ => runtime::throw_type_error(\"events.getMaxListeners target must be an AbortSignal\".into()), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "events.setMaxListeners" => format!(
            "{{ let limit = {}; let value = {}; if !limit.is_finite() || limit < 0.0 {{ runtime::throw_range_error(\"The value of n is out of range\".into()); }} match value {{ NativeValue::AbortSignal(signal) | NativeValue::AbortControllerAbort(signal) => runtime::abort_signal_set_max_listeners(&signal, limit), _ => runtime::throw_type_error(\"events.setMaxListeners target must be an AbortSignal\".into()), }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "events.defaultMaxListeners" => "10.0".into(),
        Expr::LibCall { r#fn, args, .. } if r#fn == "process.nextTick" => format!(
            "{{ let callback = {}; let args = {}; if !native_value_is_function(&callback) {{ runtime::throw_type_error_code(format!(\"The \\\"callback\\\" argument must be of type function. Received {{}}\", native_util_inherits_received(&callback)), \"ERR_INVALID_ARG_TYPE\"); }} let values = runtime::array_values(&args); runtime::process_next_tick(Box::new(move || {{ native_value_call(callback, values, \"process.nextTick\"); }})); }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "assert.equal" || r#fn == "assert.notEqual" => format!(
            "native_assert_loose({}, {}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            r#fn == "assert.notEqual"
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "assert.ok" => format!(
            "{{ let value = {}; let message = {}; runtime::assert_ok(native_value_test(&value, \"truthy\"), &message); }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isProxy" => format!(
            "matches!(&({}), NativeValue::Proxy(_))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. }
            if r#fn == "fs.statSyncNoEntry" || r#fn == "fs.lstatSyncNoEntry" =>
        {
            format!(
                "match runtime::fs_stat_sync_no_entry(&({}), {}) {{ Some(stats) => {}, None => NativeValue::Undefined }}",
                expr(&args[0], function, module),
                r#fn == "fs.statSyncNoEntry",
                boxed(&Type::Stats, "stats", module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isDate" => format!(
            "matches!(&({}), NativeValue::Date(_))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isRegExp" => format!(
            "matches!(&({}), NativeValue::Regex(_))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isPromise" => format!(
            "matches!(&({}), NativeValue::Promise(_))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isDataView" => format!(
            "native_value_is_data_view(&({}))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "utilTypes.isSharedArrayBuffer" => {
            format!("{{ let _ = {}; false }}", expr(&args[0], function, module))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.proxyNew" => format!(
            "native_proxy_new({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.reflectHas" => format!(
            "native_reflect_has({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.reflectGet" => format!(
            "native_reflect_get({}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.reflectSet" => format!(
            "native_reflect_set({}, {}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.reflectApply" => format!(
            "{{ let target = {}; let receiver = {}; let arguments = {}; native_value_call_with_this(target, receiver, native_value_apply_arguments(&arguments), \"Reflect.apply\") }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "map.subclassSeed" => format!(
            "native_map_subclass_seed({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.classLayoutIs" => format!(
            "{{ let value = {}; let expected = {}; match (native_value_class(&value), native_value_class(&expected)) {{ (Some(value), Some(expected)) => native_class_layout(value) == native_class_layout(expected), _ => false }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.constructSpread" => format!(
            "{{ let constructor = {}; let values = {}; if !native_value_is_constructor(&constructor) {{ runtime::throw_type_error(format!(\"{{}} is not a constructor\", {})); }} native_construct_callable(constructor, (0..runtime::array_len(&values) as usize).map(|index| runtime::array_get(&values, index as f64)).collect()) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.constructCallable" => format!(
            "native_construct_callable({}, vec![{}])",
            expr(&args[0], function, module),
            args.iter()
                .skip(1)
                .map(|argument| expr(argument, function, module))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.reflectOwnKeys" => format!(
            "native_reflect_own_keys({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objectOwnSymbols" => format!(
            "runtime::array_new(native_value_own_symbols(&({})))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objectOwnNames" => format!(
            "runtime::array_new(native_own_property_names(&({})))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "promise.construct" => {
            let executor = boxed(&args[0].ty(), &expr(&args[0], function, module), module);
            format!(
                "{{ let promise = runtime::promise_new(); let executor = {executor}; let _ = native_value_call(executor, vec![NativeValue::PromiseResolve(promise.clone()), NativeValue::PromiseReject(promise.clone())], \"Promise executor\"); promise }}"
            )
        }
        Expr::DynIterN { value, count, message, .. } => format!(
            "native_value_iter_n({}, {count}, {message:?})",
            expr(value, function, module)
        ),
        Expr::LibCall { r#fn, args, .. }
            if r#fn == "stats.mtimeDate" || r#fn == "stats.atimeDate" =>
        {
            format!(
                "NativeValue::Date(runtime::{}(&({})))",
                if r#fn == "stats.mtimeDate" {
                    "stats_mtime_date"
                } else {
                    "stats_atime_date"
                },
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "date.newValue" => format!(
            "NativeValue::Date(runtime::date_value_new({}))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "date.newDynamic" => format!(
            "{{ let value = {}; match value {{ NativeValue::Number(value) => NativeValue::Date(runtime::date_value_new(value)), NativeValue::String(value) => NativeValue::Date(runtime::date_value_new(runtime::date_parse_get_time(&value))), NativeValue::Date(value) => NativeValue::Date(runtime::date_value_copy(&value)), NativeValue::Boolean(value) => NativeValue::Date(runtime::date_value_new(if value {{ 1.0 }} else {{ 0.0 }})), NativeValue::Null => NativeValue::Date(runtime::date_value_new(0.0)), NativeValue::Undefined => NativeValue::Date(runtime::date_value_new(f64::NAN)), NativeValue::BigInt(_) | NativeValue::Symbol(_) => runtime::throw_type_error(\"Cannot convert value to a Date\".into()), _ => runtime::throw_type_error(\"js-rust: Date object conversion requires native ToPrimitive support\".into()), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "date.valueTime" => format!(
            "{{ let value = {}; match value {{ NativeValue::Date(value) => runtime::date_value_time(&value), _ => runtime::throw_type_error(\"Date numeric conversion requires a Date value\".into()), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "function.constructorValue" => {
            "NativeValue::WebConstructor(NATIVE_FUNCTION_CONSTRUCTOR)".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "map.constructorValue" => {
            "NativeValue::MapConstructor".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "date.constructorValue" => {
            "NativeValue::DateConstructor".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "set.constructorValue" => {
            "NativeValue::SetConstructor".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "promise.constructorValue" => {
            "NativeValue::PromiseConstructor".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "weakRef.constructorValue" => {
            "NativeValue::WebConstructor(54)".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "finalizationRegistry.constructorValue" => {
            "NativeValue::WebConstructor(55)".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "regex.constructorValue" => {
            "NativeValue::RegexConstructor".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "regex.globalValue" => {
            "native_global_regex_value()".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "legacy.unescapeGlobal" => {
            "native_global_unescape_value()".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "legacy.requireUnescape" => {
            "if !matches!(native_global_unescape_value(), NativeValue::LegacyUnescape) { runtime::throw_error_code(\"js-rust JSR1031: reassigned unescape function is not ported\".into(), \"JSR1031\"); }".into()
        }
        Expr::LibCall { r#fn, .. } if r#fn == "regex.requireGlobal" => {
            "if !matches!(native_global_regex_value(), NativeValue::RegexConstructor) { runtime::throw_error_code(\"js-rust JSR1031: reassigned RegExp constructor is not ported\".into(), \"JSR1031\"); }".into()
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "regex.constructDynamic" => format!(
            "native_regex_construct(vec![{}], true)",
            args.iter()
                .map(|arg| expr(arg, function, module))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "array.spliceMethodValue" => {
            "NativeValue::ArraySpliceMethod".into()
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.destructurable" => format!(
            "match &{} {{ NativeValue::Undefined => runtime::throw_type_error({}.to_string()), NativeValue::Null => runtime::throw_type_error({}.to_string()), _ => () }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objectRestCheck" => format!(
            "{{ let value = {}; if native_getter_has_any(&value) {{ runtime::throw_error_code(\"js-rust JSR1031: object rest with accessors is not ported\".into(), \"JSR1031\"); }} match value {{ NativeValue::Object(_) | NativeValue::Record(..) => (), _ => runtime::throw_error_code(\"js-rust JSR1031: checked-dynamic object rest requires an ordinary object without descriptor-defined properties\".into(), \"JSR1031\"), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.freezeValue" => format!(
            "native_freeze_value({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.isFrozenValue" => format!(
            "native_is_frozen_value({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.sameValue" => format!(
            "{{ let left = {}; let right = {}; match (&left, &right) {{ (NativeValue::Number(left), NativeValue::Number(right)) => runtime::number_same_value(*left, *right), _ => native_value_eq(&left, &right), }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "template.object" => {
            let Expr::StrLit { value: site, .. } = &args[0] else {
                unreachable!("IR validated");
            };
            format!(
                "{{ let cooked = {}; let raw = {}; runtime::template_object_storage({site:?}, runtime::array_values(&cooked), runtime::array_values(&raw)) }}",
                expr(&args[1], function, module),
                expr(&args[2], function, module),
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objectAssignSourceCheck" => format!(
            "{{ let value = {}; if native_getter_has_any(&value) {{ runtime::throw_error_code(\"js-rust JSR1031: Object.assign with accessors is not ported\".into(), \"JSR1031\"); }} if let NativeValue::Object(object) | NativeValue::Record(_, object) = value {{ if object.with(|data| data.symbol_properties.as_ref().is_some_and(|table| !table.own_keys(true).is_empty())) {{ runtime::throw_error_code(\"js-rust JSR1031: copying enumerable symbol properties is not ported\".into(), \"JSR1031\"); }} }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.copyEnumerableSymbols" => format!(
            "native_copy_enumerable_symbols({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objectAssignCopy" => format!(
            "native_object_assign_copy({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.hasSymbolKey" => format!(
            "native_value_has_symbol_key({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.defineOrdinaryProperty" => format!(
            "{{ let target = {}; let key = {}; let descriptor = {}; native_define_ordinary_property(target, key, descriptor) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.defineOrdinaryData" => format!(
            "{{ let target = {}; let key = {}; let descriptor = {}; native_define_ordinary_data(target, key, descriptor) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.defineProperties" => format!(
            "native_define_properties({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.getOwnPropertyDescriptors" => format!(
            "native_own_property_descriptors({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objectNumber" => {
            format!("native_object_number({})", expr(&args[0], function, module))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.getOwnPropertyDescriptor" => format!(
            "native_own_property_descriptor({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.defineOrdinaryGetter" => format!(
            "{{ let target = {}; let key = {}; let getter = {}; let enumerable = {}; let configurable = {}; native_define_ordinary_getter(target, key, getter, enumerable, configurable) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module),
            expr(&args[4], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.defineOrdinarySetter" => format!(
            "{{ let target = {}; let key = {}; let setter = {}; let enumerable = {}; let configurable = {}; native_define_ordinary_setter(target, key, setter, enumerable, configurable) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module),
            expr(&args[4], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.defineOrdinaryAccessor" => format!(
            "{{ let target = {}; let key = {}; let getter = {}; let setter = {}; let enumerable = {}; let configurable = {}; native_define_ordinary_accessor(target, key, getter, setter, enumerable, configurable) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module),
            expr(&args[4], function, module),
            expr(&args[5], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.mapKeysImmediate" => format!(
            "native_map_keys_immediate({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.arrayIteratorFirstResult" => format!(
            "native_array_iterator_first_result({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.arrayIteratorNextResult" => format!(
            "native_array_iterator_next_result({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.typedArrayNumericIndex" => format!(
            "{{ let value = {}; match value {{ NativeValue::Number(value) => value, NativeValue::BigInt(value) => runtime::bigint_to_number(&value), NativeValue::String(text) => {{ if text == \"-0\" {{ f64::NAN }} else {{ let value = runtime::number_from_string(&text); if runtime::number_to_string(value) == text {{ value }} else {{ f64::NAN }} }} }}, _ => runtime::throw_type_error(\"js-rust: dynamic numeric index invariant failed\".into()), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.compare" => format!(
            "{{ let left = {}; let right = {}; native_value_compare(left, right) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.declaredFunctionKey" => format!(
            "{{ let value = {}; native_value_own_to_string(&value).unwrap_or_else(|| {}) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.stringConstructor" => format!(
            "{{ let value = {}; match value {{ NativeValue::Symbol(symbol) => runtime::symbol_to_string(&symbol), other => native_value_string(other), }} }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "record.setOwn" => format!(
            "native_record_plan_set({}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "record.view" || r#fn == "record.checkedView" => {
            record_storage::view(value, function, module)
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "record.mutableDynView" => {
            boxed(&args[0].ty(), &expr(&args[0], function, module), module)
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "record.opaqueOwnValue" => {
            boxed(&args[0].ty(), &expr(&args[0], function, module), module)
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "callable.opaqueViewSource" => {
            boxed(&args[0].ty(), &expr(&args[0], function, module), module)
        }
        Expr::LibCall {
            r#fn, args, r#type, ..
        } if r#fn == "array.view" => {
            let Type::Array { elem: source } = args[0].ty() else {
                unreachable!("IR validated")
            };
            let Type::Array { elem: target } = r#type else {
                unreachable!("IR validated")
            };
            let read = checked(target, &boxed(&source, "value", module), module);
            let write = checked(&source, &boxed(target, "value", module), module);
            let source_type = rust_type((*source).clone(), module);
            let target_type = rust_type((**target).clone(), module);
            format!(
                "{{ let array = {}; runtime::array_mapped_source::<{target_type}, {source_type}>(&array).unwrap_or_else(|| runtime::array_mapped(array, |value| {read}, |value| {write})) }}",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "array.generator" => {
            let source = expr(&args[0], function, module);
            if matches!(args[0].ty(), Type::Array { elem } if *elem == Type::Dyn) {
                format!("runtime::generator_from_array_or({source}, NativeValue::Undefined)")
            } else {
                format!("runtime::generator_from_array({source})")
            }
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "array.fromTyped" => format!(
            "native_array_from_typed({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "abort.controllerNew" => {
            "native_abort_controller_new()".into()
        }
        Expr::LibCall {
            r#fn,
            args,
            r#type: Type::Record { shape_id },
            ..
        } if r#fn == "callable.view" => {
            let boxed = boxed(&args[0].ty(), "function.clone()", module);
            let tags = crate::ir::record_equivalence::record_representatives(
                &module.records,
                &module.unions,
            );
            format!(
                "{{ let function = {}; let boxed = {boxed}; let store = native_function_properties(&boxed).expect(\"callable view property store\"); native_callable_attach(store, boxed, {}) }}",
                expr(&args[0], function, module),
                tags[*shape_id]
            )
        }
        Expr::LibCall {
            r#fn,
            args,
            r#type: Type::Record { shape_id },
            ..
        } if r#fn == "record.fromOwn" => format!(
            "record_from_own_{shape_id}({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall {
            r#fn,
            args,
            r#type: Type::Record { shape_id },
            ..
        } if r#fn == "record.cloneOwn" => format!(
            "record_clone_own_{shape_id}({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.hasOwn" => format!(
            "native_value_has_own({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.hasOwnKey" => format!(
            "native_value_has_own_key({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.hasKey" => format!(
            "native_value_has_key({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.objKeys" => {
            format!("native_value_keys({})", expr(&args[0], function, module))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.forInKeys" => {
            format!("native_for_in_keys({})", expr(&args[0], function, module))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.fromEntries" => match args[0].ty() {
            Type::Array { elem } => {
                let pair = box_value(&elem, "runtime::array_get(&entries, index as f64)", module);
                format!(
                    "{{ let entries = {}; let object = runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }}); for index in 0..runtime::array_len(&entries) as usize {{ let pair = {pair}; if !native_value_is_array(&pair) && !matches!(&pair, NativeValue::Object(_) | NativeValue::Record(..)) {{ runtime::throw_type_error(\"Iterator value is not an entry object\".into()); }} let key = native_value_string(native_value_get(pair.clone(), runtime::string(\"0\"))); let value = native_value_get(pair, runtime::string(\"1\")); object.with_mut(|data| js_data_set(&mut data.entries, key, value)); }} NativeValue::Object(object) }}",
                    expr(&args[0], function, module)
                )
            }
            Type::Map { key, .. } if *key == Type::String => {
                // Typed Maps are views over owning NativeValue storage whose
                // entries were already boxed by the view's `write`; copy those
                // owning values in insertion order.
                format!(
                    "{{ let entries = {}; let object = runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }}); let storage: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>> = &entries.storage; storage.with(|entries| {{ for (key, value) in &entries.entries {{ let value = value.clone(); object.with_mut(|data| js_data_set(&mut data.entries, key.clone(), value)); }} }}); NativeValue::Object(object) }}",
                    expr(&args[0], function, module)
                )
            }
            ty @ (Type::Map { .. } | Type::Dyn) => {
                let input = expr(&args[0], function, module);
                let owner = if ty == Type::Dyn {
                    input
                } else {
                    box_value(&ty, &input, module)
                };
                // Key conversion can mutate the map. Read one entry at a time
                // and release the storage borrow before invoking user code.
                format!(r#"{{
                    let owner = {owner};
                    let object = runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }});
                    if let Some(cursor) = native_map_cursor(&owner) {{ loop {{
                        let index = cursor.index.get();
                        let Some((key, value)) = native_map_entry_at(&owner, index) else {{ break }};
                        cursor.index.set(index + 1);
                        let key = match key {{
                            NativeValue::Object(_) | NativeValue::Record(_, _) | NativeValue::Proxy(_) => native_ordinary_string_primitive(key),
                            _ => key,
                        }};
                        if let NativeValue::Symbol(key) = key {{
                            native_value_symbol_set(NativeValue::Object(object.clone()), key, value);
                        }} else {{
                            let key = native_join_element_string(key);
                            object.with_mut(|data| js_data_set(&mut data.entries, key, value));
                        }}
                    }} NativeValue::Object(object) }} else {{ native_object_from_entries(owner) }}
                }}"#)
            }
            _ => unreachable!("validated Object.fromEntries"),
        },
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.fromSearchParams" => format!(
            "{{ let value = {}; let NativeValue::SearchParams(params) = value else {{ runtime::throw_type_error(\"Object.fromEntries requires URLSearchParams\".into()) }}; let object = runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }}); for index in 0..runtime::search_params_size(&params) as usize {{ let key = runtime::search_params_key_at(&params, index as f64); let value = NativeValue::String(runtime::search_params_value_at(&params, index as f64)); object.with_mut(|data| js_data_set(&mut data.entries, key, value)); }} NativeValue::Object(object) }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.fromHeaders" => format!(
            "{{ let value = {}; let NativeValue::Headers(headers) = value else {{ runtime::throw_type_error(\"Object.fromEntries requires Headers\".into()) }}; let object = runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }}); let mut entries = runtime::http_request_headers(&headers); entries.sort_by(|(left, _), (right, _)| left.cmp(right)); for (key, value) in entries {{ object.with_mut(|data| js_data_set(&mut data.entries, key, NativeValue::String(value))); }} NativeValue::Object(object) }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "array.pushApplyDynamic" => format!(
            "native_array_push_apply({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.callSpread" => format!(
            "{{ let callee = {}; let values = {}; let arguments = (0..runtime::array_len(&values) as usize).map(|index| runtime::array_get(&values, index as f64)).collect(); native_value_call(callee, arguments, \"dynamic spread call\") }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.callWithThisSpread" => format!(
            "{{ let callee = {}; let receiver = {}; let values = {}; let arguments = (0..runtime::array_len(&values) as usize).map(|index| runtime::array_get(&values, index as f64)).collect(); native_value_call_with_this(callee, receiver, arguments, \"dynamic spread method\") }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.invokeSpread" => format!(
            "{{ let receiver = {}; let method = {}; let callee = native_value_get(receiver.clone(), method.clone()); let values = {}; let arguments = (0..runtime::array_len(&values) as usize).map(|index| runtime::array_get(&values, index as f64)).collect(); native_value_call_with_this(callee, receiver, arguments, method.to_utf8_lossy()) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "url.newValue" => format!(
            "NativeValue::Url(runtime::url_new(&({})))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, .. } if r#fn == "searchParams.newValue" => {
            "NativeValue::SearchParams(runtime::search_params_new())".into()
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "searchParams.parseValue" => format!(
            "NativeValue::SearchParams(runtime::search_params_parse(&({})))",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "searchParams.from" => format!(
            "native_search_params_from({})",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "searchParams.keysArray" => format!(
            "{{ let NativeValue::SearchParams(params) = {} else {{ runtime::throw_type_error(\"Value of this must be of type URLSearchParams\".into()) }}; runtime::search_params_keys(&params) }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "searchParams.valuesArray" => format!(
            "{{ let NativeValue::SearchParams(params) = {} else {{ runtime::throw_type_error(\"Value of this must be of type URLSearchParams\".into()) }}; runtime::array_new((0..runtime::search_params_size(&params) as usize).map(|index| runtime::search_params_value_at(&params, index as f64)).collect()) }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "searchParams.entriesArray" => format!(
            "{{ let NativeValue::SearchParams(params) = {} else {{ runtime::throw_type_error(\"Value of this must be of type URLSearchParams\".into()) }}; runtime::array_new((0..runtime::search_params_size(&params) as usize).map(|index| runtime::array_new(vec![runtime::search_params_key_at(&params, index as f64), runtime::search_params_value_at(&params, index as f64)])).collect()) }}",
            expr(&args[0], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "url.newValueOptionalBase" => format!(
            "{{ let input = {}; let base = {}; let text = native_value_string(input); NativeValue::Url(if matches!(&base, NativeValue::Undefined) {{ runtime::url_new(&text) }} else {{ runtime::url_new_base(&text, &native_value_string(base)) }}) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "url.newValueBase" => format!(
            "NativeValue::Url(runtime::url_new_base(&({}), &({})))",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "array.setSloppy" => format!(
            "{{ let array = {}; let index = {}; let value = {}; if !runtime::array_is_template_frozen(&array) {{ runtime::array_set(&array, index, value); }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "array.setLengthSloppy" => format!(
            "{{ let array = {}; let length = {}; if !runtime::array_is_template_frozen(&array) {{ runtime::array_set_length(&array, length); }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.keySet" => format!(
            "native_value_set({}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.keySetComputed" => format!(
            "{{ let object = {}; let key = {}; let field = {}; match key {{ NativeValue::Symbol(key) => native_value_symbol_set(object, key, field), other => native_value_set(object, native_value_string(other), field) }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.keySetSloppy" => format!(
            "{{ let object = {}; let key = {}; let field = {}; if !native_array_is_template_frozen(&object) && !native_frozen_string_write_blocked(&object, &key) {{ native_value_set(object, key, field); }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.keySetComputedSloppy" => format!(
            "{{ let object = {}; let key = {}; let field = {}; match key {{ NativeValue::Symbol(key) => {{ let blocked = native_value_own_symbol_property(&object, &key).map(|property| !property.writable).unwrap_or_else(|| native_object_frozen(&object)); if !native_array_is_template_frozen(&object) && !blocked {{ native_value_symbol_set(object, key, field); }} }}, other => {{ let key = native_value_string(other); if !native_array_is_template_frozen(&object) && !native_frozen_string_write_blocked(&object, &key) {{ native_value_set(object, key, field); }} }} }} }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),

        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.keyDelete" => format!(
            "{{ let object = {}; let key = {}; let strict = {}; runtime::native_delete_property(&object, &key, strict) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.keyDeleteComputed" => format!(
            "{{ let receiver = {}; let key = {}; let strict = {}; native_delete_computed(receiver, key, strict) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ),
        Expr::DynFrom { value, .. } => boxed(&value.ty(), &expr(value, function, module), module),
        Expr::DynCheck { value, r#type, .. } => {
            checked_owned(r#type, &expr(value, function, module), module)
        }
        Expr::DynObjLit { fields, .. } => {
            // Literal data properties are created in source order. For
            // distinct static names, no prior entry can need replacement.
            // Keep the existing path for symbols, computed keys, duplicates
            // and prototype syntax. Never evaluate a value twice.
            let mut names = std::collections::HashSet::new();
            if !fields.is_empty()
                && fields.iter().all(|field| {
                    matches!(&field.key, Expr::StrLit { value, .. }
                        if value != "__proto__" && names.insert(value.as_str()))
                })
            {
                let mut body = format!(
                    "{{ let mut literal_entries = Vec::with_capacity({}); ",
                    fields.len()
                );
                for field in fields {
                    let key = expr(&field.key, function, module);
                    let value = expr(&field.value, function, module);
                    write!(body, "{{ let key = {key}; let value = {value}; literal_entries.push((key, value)); }}").unwrap();
                }
                body.push_str("native_literal_object(literal_entries) }");
                return Some(body);
            }
            let fields = fields
                .iter()
                .map(|field| {
                    let key = expr(&field.key, function, module);
                    let value = expr(&field.value, function, module);
                    if field.key.ty() == Type::Symbol {
                        format!("{{ let key = {key}; let value = {value}; native_value_symbol_set(object.clone(), key, value); }}")
                    } else if field.key.ty() == Type::Dyn {
                        // The key converts before the value is evaluated.
                        format!("{{ let key = match {key} {{ NativeValue::Symbol(key) => Ok(key), key => Err(native_value_string(key)) }}; let value = {value}; match key {{ Ok(key) => native_value_symbol_set(object.clone(), key, value), Err(key) => native_value_set(object.clone(), key, value) }}; }}")
                    } else {
                        format!("{{ let key = {key}; let value = {value}; native_value_set(object.clone(), key, value); }}")
                    }
                })
                .collect::<String>();
            format!(
                "{{ let object = native_object_new(); {fields} object }}"
            )
        }
        Expr::DynArrLit { elems, .. } => format!(
            "NativeValue::Array(runtime::array_new(vec![{}]))",
            elems
                .iter()
                .map(|e| expr(e, function, module))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::DynKeyGet { value, key, .. } => {
            let value = expr(value, function, module);
            if let Expr::StrLit { value: name, .. } = &**key {
                return Some(format!("native_value_get_static({value}, {name:?})"));
            }
            let key_value = expr(key, function, module);
            match key.ty() {
                Type::Symbol => format!("native_value_symbol_get({value}, {key_value})"),
                Type::Dyn => format!(
                    "{{ let value = {value}; let key = {key_value}; match key {{ NativeValue::Symbol(symbol) => native_value_symbol_get(value, symbol), other => native_value_get(value, native_value_string(other)), }} }}"
                ),
                _ => format!("native_value_get({value}, {key_value})"),
            }
        }
        Expr::DynTest {
            value,
            test,
            negated,
            ..
        } => format!(
            "{}native_value_test(&({}), {test:?})",
            if *negated { "!" } else { "" },
            expr(value, function, module)
        ),
        Expr::DynScalarEq {
            left,
            right,
            negated,
            ..
        } => format!(
            "{}native_value_eq(&({}), &({}))",
            if *negated { "!" } else { "" },
            expr(left, function, module),
            expr(right, function, module)
        ),
        Expr::DynLooseEq {
            left,
            right,
            negated,
            ..
        } => format!(
            "{}native_value_abstract_eq(&({}), &({}))",
            if *negated { "!" } else { "" },
            expr(left, function, module),
            expr(right, function, module)
        ),
        Expr::DynInvoke {
            recv,
            method,
            callee_name,
            optional,
            args,
            ..
        } => {
            let invoke = format!(
                "native_value_invoke(recv, method, {method:?}, vec![{}], {callee_name:?})",
                args.iter()
                    .map(|e| expr(e, function, module))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let method_value = method
                .strip_prefix('\0')
                .and_then(crate::ir::well_known_symbol)
                .map(|symbol| {
                    format!(
                        "native_value_symbol_get(recv.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::{symbol}))"
                    )
                })
                .unwrap_or_else(|| format!("native_value_method(recv.clone(), {method:?})"));
            format!(
                "{{ let recv: NativeValue = {}; let method = {method_value}; {} }}",
                expr(recv, function, module),
                if *optional {
                    format!(
                        "if matches!(method, NativeValue::Null | NativeValue::Undefined) {{ NativeValue::Undefined }} else {{ {invoke} }}"
                    )
                } else {
                    invoke
                }
            )
        }
        Expr::DynCall {
            callee,
            callee_name,
            args,
            ..
        } => receivers::call(callee, args, Some(callee_name), function, module),
        _ => return None,
    })
}

pub(super) fn promise_expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    let Expr::Intrinsic {
        name, args, r#type, ..
    } = value
    else {
        return None;
    };
    if name == "promise.valueView" {
        let [source] = args.as_slice() else {
            unreachable!("validated Promise value view")
        };
        return Some(expr(source, function, module));
    }
    if name == "promise.block" {
        let [promise] = args.as_slice() else {
            unreachable!("validated blocking await")
        };
        let checked = checked_value(r#type, "raw", module);
        return Some(format!(
            "{{ let raw = runtime::promise_block(&({})); {checked} }}",
            expr(promise, function, module)
        ));
    }
    if name == "object.nullConstructor" {
        return Some("native_null_constructor()".into());
    }
    if name == "object.constructNull" {
        return Some(format!(
            "native_construct_null({})",
            expr(&args[0], function, module)
        ));
    }
    if name == "object.createNull" {
        return Some("NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: true, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }))".into());
    }
    if name == "object.setPrototypeNull" {
        return Some(format!(
            "native_set_object_prototype({}, NativeValue::Null)",
            expr(&args[0], function, module)
        ));
    }
    if name == "object.setPrototype" {
        return Some(format!(
            "native_set_object_prototype({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ));
    }
    if name == "weakRef.new" {
        return Some(format!(
            "native_weak_ref_new({})",
            expr(&args[0], function, module)
        ));
    }
    if name == "finalizationRegistry.new" {
        return Some(format!(
            "native_finalization_registry_new({})",
            expr(&args[0], function, module)
        ));
    }
    if name == "arrayBuffer.new" {
        return Some(format!(
            "NativeValue::ArrayBuffer(runtime::bytes_alloc::<u8>({}))",
            expr(&args[0], function, module)
        ));
    }
    if name == "formData.new" {
        if !args.is_empty() {
            let values = args
                .iter()
                .map(|arg| expr(arg, function, module))
                .collect::<Vec<_>>()
                .join(", ");
            return Some(format!(
                r#"{{ let args = [{values}]; if !matches!(&args[0], NativeValue::Undefined) {{ runtime::throw_type_error("FormData constructor: Argument 1 could not be converted to: undefined.".into()); }} NativeValue::FormData(runtime::array_new(Vec::new())) }}"#
            ));
        }
        return Some("NativeValue::FormData(runtime::array_new(Vec::new()))".into());
    }
    if name == "blob.new" {
        return Some(format!(
            "native_blob_new({}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ));
    }
    if name == "file.new" {
        return Some(format!(
            "native_file_new({}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ));
    }
    if name == "web.writableStreamNew" {
        return Some(format!(
            "native_writable_stream_new({})",
            expr(&args[0], function, module)
        ));
    }
    if name == "global.object" {
        return Some("native_global_object()".into());
    }
    if name == "global.bufferConstructor" {
        return Some("native_buffer_constructor_value()".into());
    }
    if name == "global.webAssembly" {
        return Some("native_webassembly_value()".into());
    }

    if name == "global.math" {
        return Some("native_math_value()".into());
    }
    if name == "global.json" {
        return Some("native_json_value()".into());
    }
    if name == "global.objectConstructor" {
        return Some("NativeValue::ObjectConstructor".into());
    }
    if name == "global.reflect" {
        return Some("native_reflect_value()".into());
    }
    if name == "global.bufferModule" {
        return Some("native_buffer_module_value()".into());
    }
    if name == "global.navigator" {
        return Some("native_navigator_value()".into());
    }
    if name == "global.performance" {
        return Some("native_performance_value()".into());
    }
    if name == "global.structuredClone" {
        return Some("NativeValue::Host(\"globalThis\", \"structuredClone\")".into());
    }
    if name == "global.iteratorConstructor" {
        return Some("NativeValue::Host(\"globalThis\", \"Iterator\")".into());
    }
    if name == "global.abortController" {
        return Some("NativeValue::Host(\"globalThis\", \"AbortController\")".into());
    }
    if name == "global.process" {
        return Some("native_process_value()".into());
    }
    if name == "global.fetch" {
        return Some("NativeValue::Fetch".into());
    }
    if name == "global.abortSignal" {
        return Some("NativeValue::AbortSignalConstructor".into());
    }
    if name == "global.webcrypto" {
        return Some("native_webcrypto_value()".into());
    }
    if let Some(kind) = match name.as_str() {
        "global.readableStreamConstructor" => Some(0),
        "global.transformStreamConstructor" => Some(119),
        "global.blobConstructor" => Some(1),
        "global.urlSearchParamsConstructor" => Some(2),
        "global.fileConstructor" => Some(3),
        "global.urlConstructor" => Some(4),
        "global.messagePortConstructor" => Some(5),
        "global.responseConstructor" => Some(6),
        "global.requestConstructor" => Some(11),
        "global.headersConstructor" => Some(7),
        "global.formDataConstructor" => Some(8),
        "global.uint8ArrayConstructor" => Some(9),
        "global.arrayConstructor" => Some(10),
        "global.symbolConstructor" => Some(12),
        "function.toString.value" => Some(37),
        "function.bind.value" => Some(38),
        "function.apply.value" => Some(39),
        "global.eval" => Some(30),
        "global.bigintConstructor" => Some(28),
        "global.arrayBufferConstructor" => Some(40),
        "global.dataViewConstructor" => Some(41),
        "global.setImmediate" => Some(111),
        "global.queueMicrotask" => Some(112),
        "global.setTimeout" => Some(113),
        "global.setInterval" => Some(114),
        "global.clearTimeout" => Some(115),
        "global.clearInterval" => Some(116),
        "global.clearImmediate" => Some(117),
        "global.float16ArrayConstructor" => Some(110),
        "global.float32ArrayConstructor" => Some(42),
        "global.float64ArrayConstructor" => Some(43),
        "global.int8ArrayConstructor" => Some(44),
        "global.int16ArrayConstructor" => Some(45),
        "global.int32ArrayConstructor" => Some(46),
        "global.uint8ClampedArrayConstructor" => Some(47),
        "global.uint16ArrayConstructor" => Some(48),
        "global.uint32ArrayConstructor" => Some(49),
        "global.bigInt64ArrayConstructor" => Some(50),
        "global.bigUint64ArrayConstructor" => Some(51),
        "global.weakMapConstructor" => Some(52),
        "global.weakSetConstructor" => Some(53),
        "global.weakRefConstructor" => Some(54),
        "global.finalizationRegistryConstructor" => Some(55),
        "global.proxyConstructor" => Some(56),
        _ => None,
    } {
        return Some(format!("NativeValue::WebConstructor({kind})"));
    }
    if name == "global.intl" {
        return Some("native_intl_value()".into());
    }
    if name == "global.intlSegmenterUnavailable" {
        return Some(
            "runtime::throw_type_error(\"Intl.Segmenter is not a constructor\".into())".into(),
        );
    }
    if name == "global.unbound" {
        return Some(format!(
            "runtime::throw_reference_error(format!(\"{{}} is not defined\", {}.as_ref()))",
            expr(&args[0], function, module)
        ));
    }
    if name == "inspector.session.new" {
        return Some("native_inspector_session()".into());
    }
    if matches!(
        name.as_str(),
        "inspector.session.connect" | "inspector.session.disconnect"
    ) {
        return Some(format!(
            "{{ let _session = {}; }}",
            expr(&args[0], function, module)
        ));
    }
    if name == "inspector.session.post" {
        return Some(format!(
            "{{ let _session = {}; let method = {}; let _params = {}; let callback = {}; native_inspector_post(method, callback); }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module),
        ));
    }
    if let Some(member) = name.strip_prefix("module.")
        && matches!(
            member,
            "link" | "request" | "register" | "finish" | "reset" | "require" | "main"
        )
    {
        let argument = |index: usize| expr(&args[index], function, module);
        let file = |index: usize| match &args[index] {
            Expr::StrLit { value, .. } => value.as_str(),
            _ => unreachable!("validated module file"),
        };
        return Some(match member {
            "link" => format!(
                "native_module_link(&{:?}, {})",
                file(0).split('\n').collect::<Vec<_>>(),
                argument(1)
            ),
            "request" => format!("native_module_request({}, {})", argument(0), argument(1)),
            "register" => format!(
                "native_module_register({}, {}, {:?}, {})",
                argument(0),
                argument(1),
                file(2),
                argument(3)
            ),
            "finish" => format!("native_module_finish({}, {})", argument(0), argument(1)),
            "reset" => match &args[0] {
                Expr::NumLit { value, .. } => format!("native_module_reset_{value}()"),
                _ => unreachable!("validated module index"),
            },
            "require" => format!("NativeValue::Host(\"require\", {:?})", file(0)),
            _ => "native_module_main()".into(),
        });
    }
    if name == "module.require.missing" && args.len() == 2 {
        let Expr::StrLit { value: file, .. } = &args[1] else {
            unreachable!("validated module file");
        };
        return Some(format!(
            "native_module_missing({}.to_utf8_lossy(), {file:?})",
            expr(&args[0], function, module)
        ));
    }
    if name == "module.require.missing" {
        return Some(format!(
            "runtime::throw_error_code(format!(\"Cannot find module '{{}}'\", {}.to_utf8_lossy()), \"MODULE_NOT_FOUND\")",
            expr(&args[0], function, module)
        ));
    }
    if name == "promise.allInput" {
        let Type::Promise { inner } = value.ty() else {
            unreachable!("validated dynamic Promise.all")
        };
        let Type::Array { elem } = inner.as_ref() else {
            unreachable!("validated dynamic Promise.all result")
        };
        let [input] = args.as_slice() else {
            unreachable!("validated dynamic Promise.all input")
        };
        let checked = checked_value(elem, "raw", module);
        let array = format!(
            "runtime::array_new(values.into_iter().map(|value| {{ let raw = *value.downcast::<NativeValue>().expect(\"js-rust: Promise.all dynamic payload ABI\"); {checked} }}).collect())"
        );
        let boxed = box_value(inner.as_ref(), &array, module);
        return Some(format!(
            "{{ let entries = {}; let handles = runtime::array_values(&entries).into_iter().map(|entry| runtime::promise_to_handle(&entry)).collect(); runtime::promise_all_tuple(handles, |values| {boxed}) }}",
            expr(input, function, module)
        ));
    }
    if name == "promise.allValuesInput" {
        let Type::Promise { inner } = value.ty() else {
            unreachable!("validated value Promise.all")
        };
        let Type::Array { elem: result_elem } = inner.as_ref() else {
            unreachable!("validated value Promise.all result")
        };
        let [input] = args.as_slice() else {
            unreachable!("validated value Promise.all input")
        };
        let Type::Array { elem: source_elem } = input.ty() else {
            unreachable!("validated value Promise.all source")
        };
        let boxed_entry = box_value(source_elem.as_ref(), "entry", module);
        let checked = checked_value(result_elem, "raw", module);
        let array = format!(
            "runtime::array_new(values.into_iter().map(|value| {{ let raw = *value.downcast::<NativeValue>().expect(\"js-rust: Promise.all value payload ABI\"); {checked} }}).collect())"
        );
        let boxed_result = box_value(inner.as_ref(), &array, module);
        return Some(format!(
            "{{ let entries = {}; let handles = runtime::array_values(&entries).into_iter().map(|entry| {{ let promise = native_promise_resolved({boxed_entry}); runtime::promise_to_handle(&promise) }}).collect(); runtime::promise_all_tuple(handles, |values| {boxed_result}) }}",
            expr(input, function, module)
        ));
    }
    if name == "promise.allDiscard" {
        let handles = args
            .iter()
            .map(|arg| {
                format!(
                    "runtime::promise_to_handle(&({}))",
                    expr(arg, function, module)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Some(format!(
            "runtime::promise_all_tuple(vec![{handles}], |values| NativeValue::Array(runtime::array_new(values.into_iter().map(|value| *value.downcast::<NativeValue>().expect(\"js-rust: erased Promise.all payload ABI\")).collect())))"
        ));
    }
    if name == "promise.raceValues" {
        // Promise.race over an iterable: each entry is Promise.resolve(value).
        return Some(format!(
            "{{ let values = runtime::array_values(&({})); runtime::promise_race(values.into_iter().map(native_promise_resolved).collect()) }}",
            expr(&args[0], function, module)
        ));
    }
    if name == "promise.raceArray" {
        let entries = args
            .iter()
            .map(|arg| expr(arg, function, module))
            .collect::<Vec<_>>()
            .join(", ");
        return Some(format!("runtime::promise_race(vec![{entries}])"));
    }
    if name == "promise.allSettled" {
        // Each entry is Promise.resolve(value); settlement records keep order.
        return Some(format!(
            "{{ let values = runtime::array_values(&({})); runtime::promise_all_settled(values.into_iter().map(|value| runtime::promise_to_handle(&native_promise_resolved(value))).collect(), |outcomes| NativeValue::Array(runtime::array_new(outcomes.into_iter().map(|outcome| {{ let entries = match outcome {{ Ok(value) => vec![(runtime::string(\"status\"), NativeValue::String(runtime::string(\"fulfilled\"))), (runtime::string(\"value\"), *value.downcast::<NativeValue>().expect(\"js-rust: Promise.allSettled payload ABI\"))], Err(reason) => vec![(runtime::string(\"status\"), NativeValue::String(runtime::string(\"rejected\"))), (runtime::string(\"reason\"), native_caught(reason))] }}; NativeValue::Object(runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries, hash_index: NativeHashIndex::default() }})) }}).collect()))) }}",
            expr(&args[0], function, module)
        ));
    }
    if name == "promise.allArray" {
        let Type::Promise { inner } = value.ty() else {
            unreachable!("validated Promise.all array")
        };
        let Type::Array { elem } = inner.as_ref() else {
            unreachable!("validated Promise.all array result")
        };
        let handles = args
            .iter()
            .map(|arg| {
                format!(
                    "runtime::promise_to_handle(&({}))",
                    expr(arg, function, module)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let checked = checked_value(elem, "raw", module);
        let array = format!(
            "runtime::array_new(values.into_iter().map(|value| {{ let raw = *value.downcast::<NativeValue>().expect(\"js-rust: Promise.all array payload ABI\"); {checked} }}).collect())"
        );
        let boxed = box_value(inner.as_ref(), &array, module);
        return Some(format!(
            "runtime::promise_all_tuple(vec![{handles}], |values| {boxed})"
        ));
    }
    if name == "promise.allTuple" {
        let Type::Promise { inner } = value.ty() else {
            unreachable!("validated Promise.all tuple")
        };
        let Type::Record { shape_id } = inner.as_ref() else {
            unreachable!("validated Promise.all tuple record")
        };
        let record = &module.records[*shape_id];
        let handles = args
            .iter()
            .map(|arg| {
                format!(
                    "runtime::promise_to_handle(&({}))",
                    expr(arg, function, module)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let reads = record
            .declared_order
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let field = record
                    .fields
                    .iter()
                    .find(|field| &field.name == name)
                    .expect("validated tuple field");
                let checked = checked_value(&field.r#type, &format!("raw_{index}"), module);
                format!(
                    "let raw_{index} = *values.next().expect(\"js-rust: missing Promise.all tuple slot\").downcast::<NativeValue>().expect(\"js-rust: Promise.all tuple payload ABI\"); let value_{index} = {checked};"
                )
            })
            .collect::<String>();
        let keys = record
            .declared_order
            .iter()
            .map(|name| format!("{name:?}.into()"))
            .collect::<Vec<_>>()
            .join(", ");
        let fields = record
            .declared_order
            .iter()
            .enumerate()
            .map(|(index, name)| format!("{}: Some(value_{index})", field_name(name)))
            .collect::<Vec<_>>()
            .join(", ");
        let tuple = format!(
            "runtime::Gc::new(R{shape_id} {{ source: None, own_keys: vec![{keys}], {fields} }})"
        );
        let boxed = box_value(inner.as_ref(), &tuple, module);
        return Some(format!(
            "runtime::promise_all_tuple(vec![{handles}], |values| {{ let mut values = values.into_iter(); {reads} {boxed} }})"
        ));
    }
    if name == "module.import.lazy" {
        let [namespace, Expr::Closure { fn_name, .. }] = args.as_slice() else {
            unreachable!("validated module import")
        };
        let index = module
            .functions
            .iter()
            .position(|function| &function.name == fn_name)
            .expect("validated module initializer");
        let value = boxed(&namespace.ty(), &expr(namespace, function, module), module);
        let cache = storage::cache(module, index);
        return Some(format!(
            "{{ let cache = {cache}; runtime::module_import_cached_map(cache, move || {{ native_module_eval_{index}(); runtime::promise_resolved(()) }}, move |_| {{ let value = {value}; native_promise_plain(&value); value }}) }}"
        ));
    }
    if name == "module.import.cjs" {
        let [namespace, Expr::Closure { fn_name, .. }] = args.as_slice() else {
            unreachable!("validated CommonJS module import")
        };
        let initializer = function_name(fn_name);
        let value = boxed(&namespace.ty(), &expr(namespace, function, module), module);
        return Some(format!(
            "runtime::module_import(move || {{ let _ = {initializer}(); let value = {value}; native_promise_plain(&value); native_promise_resolved(value) }})"
        ));
    }
    if name == "module.cjsNamespace" {
        let Some((exports, names)) = args.split_first() else {
            unreachable!("validated CommonJS namespace")
        };
        // Node's namespace for a CommonJS module: `default` is module.exports
        // beside the lexer-detected names, read from module.exports; keys are
        // sorted and the object has no prototype.
        let names = names
            .iter()
            .map(|name| match name {
                Expr::StrLit { value, .. } => format!("{value:?}"),
                _ => unreachable!("validated CommonJS namespace name"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Some(format!(
            "{{ let exports = {}; let mut entries = vec![(runtime::string(\"default\"), exports.clone())]; let names: &[&str] = &[{names}]; for name in names {{ let key = runtime::string(name); let value = native_value_get(exports.clone(), key.clone()); entries.push((key, value)); }} entries.sort_by(|left, right| left.0.cmp(&right.0)); NativeValue::Object(runtime::Gc::new(NativeMap {{ null_prototype: true, symbol_properties: None, entries, hash_index: NativeHashIndex::default() }})) }}",
            expr(exports, function, module)
        ));
    }
    if let Some(op @ ("importKey" | "sign" | "verify")) = name.strip_prefix("crypto.subtle.") {
        let args = args
            .iter()
            .map(|a| expr(a, function, module))
            .collect::<Vec<_>>()
            .join(", ");
        return Some(format!("native_hmac_promise({op:?}, vec![{args}])"));
    }
    if name == "promise.rejectUnported" {
        let [label] = args.as_slice() else {
            unreachable!("validated unported promise rejection")
        };
        return Some(format!(
            "{{ let label = {}; runtime::promise_rejected(runtime::caught_value(runtime::error_new_code(\"Error\", runtime::string(&format!(\"js-rust: {{}} is not ported\", label.to_utf8_lossy())), \"JSR1031\"))) }}",
            expr(label, function, module)
        ));
    }
    if name == "module.import.unported" {
        let [specifier] = args.as_slice() else {
            unreachable!("validated unported module import")
        };
        return Some(format!(
            "{{ let specifier = {}; runtime::promise_rejected(runtime::caught_value(runtime::error_new_code(\"Error\", runtime::string(&format!(\"js-rust: dynamic import of '{{}}' needs lazy module evaluation, which is not ported\", specifier.to_utf8_lossy())), \"JSR1031\"))) }}",
            expr(specifier, function, module)
        ));
    }
    if name == "module.import.missing" {
        let [specifier] = args.as_slice() else {
            unreachable!("validated missing module import")
        };
        return Some(format!(
            "{{ let specifier = {}; runtime::promise_rejected(runtime::caught_value(runtime::error_new_code(\"Error\", runtime::string(&format!(\"Cannot find package '{{}}' imported from native module\", specifier.to_utf8_lossy())), \"ERR_MODULE_NOT_FOUND\"))) }}",
            expr(specifier, function, module)
        ));
    }
    if name != "promise.resolve" && name != "promise.reject" && name != "module.import.inert" {
        return None;
    }
    let value = if let Some(arg) = args.first() {
        boxed(&arg.ty(), &expr(arg, function, module), module)
    } else {
        "NativeValue::Undefined".into()
    };
    if name == "module.import.inert" {
        Some(format!(
            "runtime::module_import(move || native_promise_resolved({value}))"
        ))
    } else if name == "promise.reject" {
        Some(format!(
            // Same payload as the resolve arm; annotated so a discarded
            // `Promise.reject(error)` statement still has a concrete type.
            "runtime::promise_rejected::<NativeValue>(runtime::caught_value({value}))"
        ))
    } else {
        Some(format!("native_promise_resolved({value})"))
    }
}

pub(super) fn box_value(ty: &Type, value: &str, module: &Emission<'_>) -> String {
    boxed(ty, value, module)
}

pub(super) fn checked_value(ty: &Type, value: &str, module: &Emission<'_>) -> String {
    checked(ty, value, module)
}

/// An erased `AsyncLocalStorage` instance keeps its context handle in the
/// native class's hidden field; its methods run on that handle. Subclass
/// instances keep their own method dispatch.
fn async_storage_definitions(module: &Emission<'_>, out: &mut String) {
    let base = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_AsyncLocalStorage");
    let Some(base) = base else {
        out.push_str("#[allow(dead_code)] fn native_async_storage_handle(_: &NativeValue) -> Option<f64> { None }\n");
        return;
    };
    let field = field_name("[[AsyncContextHandle]]");
    writeln!(
        out,
        "fn native_async_storage_handle(value: &NativeValue) -> Option<f64> {{ let NativeValue::Instance(object) = value else {{ return None; }}; if object.with(|object| object.kind) != {base} {{ return None; }} match instance_get_{base}_{field}(object.clone()) {{ NativeValue::Number(handle) => Some(handle), _ => None }} }}"
    )
    .unwrap();
}

/// Symbol-keyed own properties of an array, whatever its element view.
fn array_symbol_definitions(types: &[Type], out: &mut String) {
    let arrays = std::iter::once("NativeValue::Array(array)".to_string())
        .chain(
            types
                .iter()
                .enumerate()
                .filter(|&(_index, ty)| matches!(ty, Type::Array { elem } if **elem != Type::Dyn))
                .map(|(index, _ty)| format!("NativeValue::V{index}(array)")),
        )
        .collect::<Vec<_>>();
    out.push_str("fn native_array_symbol_get(value: &NativeValue, key: &runtime::JsSymbol) -> Option<NativeValue> { let stored = match value { ");
    for arm in &arrays {
        write!(out, "{arm} => runtime::array_symbol_get(array, key), ").unwrap();
    }
    out.push_str(
        "_ => None }; stored.and_then(|value| value.downcast_ref::<NativeValue>().cloned()) }\n",
    );
    out.push_str("fn native_array_symbol_set(value: &NativeValue, key: &runtime::JsSymbol, field: &NativeValue) -> bool { match value { ");
    for arm in &arrays {
        write!(out, "{arm} => {{ if native_object_frozen(value) {{ runtime::throw_type_error(\"Cannot add property, object is not extensible\".into()); }} runtime::array_symbol_set(array, key.clone(), std::rc::Rc::new(field.clone())); }}, ").unwrap();
    }
    out.push_str("_ => return false } true }\n");
}

/// Shared support code tests for an instance before it looks for a byte
/// subclass. A program without one skips that test on every property access,
/// and a program without classes has no `Instance` variant to test for.
pub(super) fn byte_subclass_guards(module: &Emission<'_>, source: &str) -> String {
    if module
        .classes
        .iter()
        .any(|class| class.name == "native_builtin_Uint8Array")
    {
        return source.to_owned();
    }
    source
        .replace("matches!(value, NativeValue::Instance(_))", "false")
        .replace("matches!(receiver, NativeValue::Instance(_))", "false")
}

/// `class X extends Uint8Array` instances keep their typed array in the native
/// base's hidden slot. A view member the subclass declares itself is its own.
fn byte_subclass_definitions(module: &Emission<'_>, out: &mut String) {
    let base = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_Uint8Array");
    let Some(base) = base else {
        out.push_str("#[allow(dead_code)] fn native_byte_subclass_bytes(_: &NativeValue) -> Option<runtime::JsBytes<u8>> { None }\n#[allow(dead_code)] fn native_byte_subclass_declares(_: &NativeValue, _: &str) -> bool { false }\n#[allow(dead_code)] fn native_byte_subclass_species(_: NativeValue, value: NativeValue, _: NativeValue, _: NativeValue) -> NativeValue { value }\n");
        return;
    };
    // The class dispatch behind `new ctor(buffer, byteOffset, length)`.
    match module
        .functions
        .iter()
        .find(|function| function.name.starts_with("native_byte_species_construct_"))
    {
        Some(construct) => writeln!(
            out,
            "fn native_byte_subclass_species(constructor: NativeValue, buffer: NativeValue, offset: NativeValue, length: NativeValue) -> NativeValue {{ {}(constructor, runtime::JsString::literal(\"value is not a constructor\"), buffer, offset, length) }}",
            construct.name
        ),
        None => writeln!(
            out,
            "fn native_byte_subclass_species(constructor: NativeValue, buffer: NativeValue, offset: NativeValue, length: NativeValue) -> NativeValue {{ native_construct_callable(constructor, vec![buffer, offset, length]) }}"
        ),
    }
    .unwrap();
    let field = field_name("[[TypedArrayData]]");
    writeln!(
        out,
        "fn native_byte_subclass_bytes(value: &NativeValue) -> Option<runtime::JsBytes<u8>> {{ let NativeValue::Instance(object) = value else {{ return None; }}; if !instance_is_{base}(object.clone()) {{ return None; }} native_value_bytes(&instance_get_{base}_{field}(object.clone())) }}"
    )
    .unwrap();
    let mut arms = String::new();
    for (index, class) in module.classes.iter().enumerate() {
        if index == base || !module.subclass(&class.name, "native_builtin_Uint8Array") {
            continue;
        }
        let mut own = Vec::new();
        let mut current = Some(class);
        while let Some(owner) = current {
            if owner.name == "native_builtin_Uint8Array" {
                break;
            }
            own.extend(owner.method_names.iter().cloned());
            own.extend(owner.fields.iter().map(|field| field.name.clone()));
            current = owner
                .base
                .as_ref()
                .and_then(|name| module.classes.iter().find(|class| &class.name == name));
        }
        own.retain(|name| {
            matches!(
                name.as_str(),
                "length"
                    | "byteLength"
                    | "byteOffset"
                    | "buffer"
                    | "set"
                    | "subarray"
                    | "slice"
                    | "fill"
                    | "copyWithin"
                    | "indexOf"
                    | "includes"
                    | "at"
                    | "join"
                    | "toString"
                    | "valueOf"
            )
        });
        own.sort();
        own.dedup();
        if !own.is_empty() {
            let names = own
                .iter()
                .map(|name| format!("{name:?}"))
                .collect::<Vec<_>>()
                .join(" | ");
            write!(arms, "{index} => matches!(name, {names}), ").unwrap();
        }
    }
    writeln!(
        out,
        "fn native_byte_subclass_declares(value: &NativeValue, name: &str) -> bool {{ let NativeValue::Instance(object) = value else {{ return false; }}; match object.with(|object| object.kind) {{ {arms}_ => false }} }}"
    )
    .unwrap();
}

/// `class X extends Map` instances (graphql's AccumulatorMap) keep their
/// JavaScript Map in the native Map base's hidden slot. Erased instances reach
/// it here; a member the subclass declares itself is not delegated.
/// The functions of the builtin modules this program reads as values.
fn node_functions(module: &Emission<'_>, out: &mut String) {
    use crate::builtins::{GLOBAL_MEMBERS, NODE_FUNCTIONS};
    let used = |owner: &str| module.node_modules.contains(owner);
    let functions = NODE_FUNCTIONS
        .iter()
        .filter(|(owner, ..)| used(owner))
        .collect::<Vec<_>>();
    let globals = GLOBAL_MEMBERS
        .iter()
        .filter(|(owner, _)| used(owner))
        .collect::<Vec<_>>();
    writeln!(
        out,
        "const NATIVE_NODE_FUNCTIONS: &[(&str, &str, &str, f64)] = &{functions:?};\nconst NATIVE_NODE_GLOBALS: &[(&str, &str)] = &{globals:?};"
    )
    .unwrap();
    out.push_str(include_str!("node_functions_support.rs"));
    let mut arms = String::new();
    for (owner, source) in [
        (
            "child_process",
            include_str!("node_functions/child_process.rs"),
        ),
        ("crypto", include_str!("node_functions/crypto.rs")),
        ("dns", include_str!("node_functions/dns.rs")),
        ("fs/promises", include_str!("node_functions/fs_promises.rs")),
        ("os", include_str!("node_functions/os.rs")),
        ("stream", include_str!("node_functions/stream.rs")),
        (
            "stream/consumers",
            include_str!("node_functions/stream_consumers.rs"),
        ),
        (
            "stream/promises",
            include_str!("node_functions/stream_promises.rs"),
        ),
        (
            "timers/promises",
            include_str!("node_functions/timers_promises.rs"),
        ),
        ("util", include_str!("node_functions/util.rs")),
        ("zlib", include_str!("node_functions/zlib.rs")),
    ] {
        if used(owner) {
            out.push_str(source);
            let function = owner.replace('/', "_");
            write!(
                arms,
                "{owner:?} => native_node_{function}_call(name, receiver, args), "
            )
            .unwrap();
        }
    }
    writeln!(
        out,
        "#[allow(unused_variables)] fn native_node_function_call(owner: &'static str, name: &'static str, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {{ match owner {{ {arms}_ => native_host_unported(owner, name) }} }}"
    )
    .unwrap();
    if used("crypto") {
        writeln!(
            out,
            "fn native_box_crypto_hash(hash: runtime::JsCryptoHash) -> NativeValue {{ {} }}",
            boxed(&Type::CryptoHash, "hash", module)
        )
        .unwrap();
    }
    let types = module.value_types();
    let child = types.iter().position(|ty| *ty == Type::Child);
    if let Some(index) = child {
        writeln!(
            out,
            "fn native_box_child(child: runtime::JsChild) -> NativeValue {{ NativeValue::V{index}(child) }}\nfn native_promise_child(promise: &runtime::JsPromise<NativeValue>, child: &NativeValue) {{ if let NativeValue::V{index}(child) = child {{ runtime::promise_own_set(promise, \"child\", child.clone()); }} }}\nfn native_child_method_call(name: &'static str, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {{ let NativeValue::V{index}(child) = &receiver else {{ runtime::throw_type_error(\"Illegal invocation\".into()) }}; if name == \"unref\" {{ runtime::child_unref(child); return NativeValue::Undefined; }} let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined); native_child_listener(child.clone(), native_value_string(argument(0)), argument(1), name == \"once\"); receiver }}"
        )
        .unwrap();
    } else {
        out.push_str("fn native_promise_child(_: &runtime::JsPromise<NativeValue>, _: &NativeValue) {}\nfn native_child_method_call(name: &'static str, _: NativeValue, _: Vec<NativeValue>) -> NativeValue { native_host_unported(\"ChildProcess\", name) }\n");
    }
}

/// The export names and constants of the builtin modules this program reads.
fn node_module_tables(module: &Emission<'_>, out: &mut String) {
    for (function, table) in [
        (
            "native_node_module_exports",
            &(|name: &str| crate::builtins::node_exports(name).map(str::to_owned))
                as &dyn Fn(&str) -> Option<String>,
        ),
        ("native_node_module_values", &|name: &str| {
            Some(crate::builtins::node_values(name)).filter(|values| !values.is_empty())
        }),
    ] {
        writeln!(
            out,
            "fn {function}(module: &str) -> &'static str {{ match module {{"
        )
        .unwrap();
        let hosts = ["process", "performance"].map(str::to_owned);
        for name in module.node_modules.iter().chain(&hosts) {
            if let Some(text) = table(name) {
                writeln!(out, "{name:?} => {text:?},").unwrap();
            }
        }
        out.push_str("_ => \"\", } }\n");
    }
}

fn map_subclass_storage(module: &Emission<'_>, out: &mut String) {
    const MEMBERS: &str = "\"get\" | \"set\" | \"has\" | \"delete\" | \"clear\" | \"forEach\" | \"keys\" | \"values\" | \"entries\" | \"size\" | \"@@iterator\"";
    let base = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_Map");
    let Some(base) = base else {
        out.push_str("#[allow(dead_code)] fn native_map_subclass_backing(_: &NativeValue) -> Option<runtime::Gc<NativeMap<NativeValue, NativeValue>>> { None }\n#[allow(dead_code)] fn native_map_subclass_storage(_: &NativeValue, _: &str) -> Option<runtime::Gc<NativeMap<NativeValue, NativeValue>>> { None }\n");
        return;
    };
    let field = field_name("[[MapData]]");
    writeln!(
        out,
        "fn native_map_subclass_backing(value: &NativeValue) -> Option<runtime::Gc<NativeMap<NativeValue, NativeValue>>> {{ let NativeValue::Instance(object) = value else {{ return None; }}; if !instance_is_{base}(object.clone()) {{ return None; }} match instance_get_{base}_{field}(object.clone()) {{ NativeValue::Map(map) => Some(map), _ => None }} }}"
    )
    .unwrap();
    let mut arms = String::new();
    for (index, class) in module.classes.iter().enumerate() {
        if index == base || !module.subclass(&class.name, "native_builtin_Map") {
            continue;
        }
        let mut own = Vec::new();
        let mut current = Some(class);
        while let Some(owner) = current {
            if owner.name == "native_builtin_Map" {
                break;
            }
            own.extend(owner.method_names.iter().cloned());
            if owner
                .symbol_methods
                .iter()
                .any(|method| matches!(method.key, crate::ir::SymbolMethodKey::Iterator))
            {
                own.push("@@iterator".into());
            }
            current = owner
                .base
                .as_ref()
                .and_then(|base| module.classes.iter().find(|class| &class.name == base));
        }
        let own = own
            .iter()
            .filter(|name| MEMBERS.contains(&format!("{name:?}")))
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>();
        if !own.is_empty() {
            writeln!(arms, "{index} => matches!(method, {}),", own.join(" | ")).unwrap();
        }
    }
    writeln!(
        out,
        "fn native_map_subclass_storage(value: &NativeValue, method: &str) -> Option<runtime::Gc<NativeMap<NativeValue, NativeValue>>> {{ if !matches!(method, {MEMBERS}) {{ return None; }} let NativeValue::Instance(object) = value else {{ return None; }}; let overridden = match object.with(|object| object.kind) {{ {arms} _ => false }}; if overridden {{ return None; }} native_map_subclass_backing(value) }}"
    )
    .unwrap();
}

/// `const { hasOwnProperty } = Object.prototype; hasOwnProperty.call(o, k)`
/// (safe-stable-stringify): the extracted method as a callable value.
const NATIVE_OBJECT_HAS_OWN_PROPERTY: &str = r#"
// The default prototype is implicit for ordinary maps and shared records.
// Resolve it only after checking own data/accessors and explicit prototypes.
// Use its live descriptor so replacement and deletion are observable.
fn native_ordinary_object_missing(object: &runtime::Gc<NativeRecordData>, key: &runtime::JsString) -> NativeValue {
    if object.with(|data| data.null_prototype) { return NativeValue::Undefined; }
    if matches!(key.well_formed_utf8(), Some("constructor" | "isPrototypeOf" | "hasOwnProperty")) {
        return native_prototype_get(native_object_prototype_value(), key, NativeValue::Object(object.clone()));
    }
    native_value_missing(key)
}
fn native_ordinary_object_construct(args: Vec<NativeValue>) -> NativeValue {
    match args.into_iter().next() {
        None | Some(NativeValue::Null | NativeValue::Undefined) => NativeValue::Object(runtime::Gc::new(
            NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }
        )),
        Some(object) if native_constructor_result_is_object(&object) => object,
        _ => runtime::throw_error_code("js-rust: Object primitive wrappers are not ported".into(), "JSR1031"),
    }
}
fn native_object_is_prototype_of(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let Some(mut current) = args.into_iter().next().filter(native_constructor_result_is_object) else {
        return NativeValue::Boolean(false);
    };
    if matches!(receiver, NativeValue::Undefined | NativeValue::Null) {
        runtime::throw_type_error("Cannot convert undefined or null to object".into());
    }
    for _ in 0..10_000 {
        current = native_value_get_prototype(current);
        if matches!(current, NativeValue::Null | NativeValue::Undefined) { return NativeValue::Boolean(false); }
        if native_value_eq(&receiver, &current) { return NativeValue::Boolean(true); }
    }
    runtime::throw_type_error("Cyclic prototype chain".into())
}
fn native_object_has_own_property(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let key = args.first().cloned().unwrap_or(NativeValue::Undefined);
    if matches!(receiver, NativeValue::Undefined | NativeValue::Null) {
        runtime::throw_type_error("Cannot convert undefined or null to object".into());
    }
    if let NativeValue::Symbol(_) = key {
        return NativeValue::Boolean(native_value_has_symbol_key(receiver, key));
    }
    let key = native_value_string(key);
    NativeValue::Boolean(native_value_has_own(native_object_prototype_target(&receiver), key))
}
"#;

/// %TypedArray%.prototype and the per-kind typed array prototypes.
const NATIVE_TYPED_ARRAY_PROTOTYPES: &str = r#"
thread_local! {
    static NATIVE_TYPED_ARRAY_BASE_PROTOTYPE: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
    static NATIVE_TYPED_ARRAY_KIND_PROTOTYPES: std::cell::RefCell<Vec<(&'static str, NativeValue)>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn native_typed_array_base_prototype() -> NativeValue {
    if let Some(value) = NATIVE_TYPED_ARRAY_BASE_PROTOTYPE.with(|slot| slot.borrow().clone()) {
        return value;
    }
    let value = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    }));
    native_define_ordinary_getter(
        value.clone(),
        NativeValue::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag)),
        NativeValue::TypedArrayToStringTag,
        NativeValue::Boolean(false),
        NativeValue::Boolean(true),
    );
    NATIVE_TYPED_ARRAY_BASE_PROTOTYPE.with(|slot| *slot.borrow_mut() = Some(value.clone()));
    value
}
fn native_typed_array_kind_prototype(tag: &'static str) -> NativeValue {
    if let Some(value) = NATIVE_TYPED_ARRAY_KIND_PROTOTYPES.with(|cache| {
        cache.borrow().iter().find(|(kind, _)| *kind == tag).map(|(_, value)| value.clone())
    }) {
        return value;
    }
    let object = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    });
    native_set_instance_prototype(&object, native_typed_array_base_prototype());
    let value = NativeValue::Object(object);
    NATIVE_TYPED_ARRAY_KIND_PROTOTYPES.with(|cache| cache.borrow_mut().push((tag, value.clone())));
    value
}
"#;

#[cfg(test)]
mod tests {
    use super::prune_unused_adapters;

    #[test]
    fn dispatch_ranges_cover_every_slot_once_including_the_last_partial_group() {
        let mut calls = String::new();
        let mut helpers = String::new();
        let arms = (0..5)
            .map(|i| format!("{i} => {i},/*{}*/\n", "x".repeat(50 * 1024)))
            .collect();
        super::dispatch_groups(
            &mut calls,
            &mut helpers,
            arms,
            "invoke",
            "v:usize)->usize",
            "v",
        );
        assert_eq!(calls.lines().count(), 3);
        for range in ["0..=1", "2..=3", "4..=4"] {
            assert!(calls.contains(&format!("InstanceMethod(kind @ {range}, _)")));
        }
        for i in 0..5 {
            assert_eq!(helpers.matches(&format!("{i} => {i},")).count(), 1);
        }
        syn::parse_file(&helpers).unwrap();
        syn::parse_str::<syn::Expr>(&format!("match callee {{ {calls} _ => 0 }}")).unwrap();
    }

    #[test]
    fn property_groups_move_every_arm_once_and_leave_small_programs_inline() {
        let arm = |i: usize, size: usize| {
            let filler = "x".repeat(size);
            (i, format!("NativeValue::V{i}(_) => {i},/*{filler}*/\n"))
        };
        let (mut calls, mut helpers) = (String::new(), String::new());
        super::property_groups(
            &mut calls,
            &mut helpers,
            &[arm(3, 10), arm(7, 10)],
            "record",
        );
        assert!(helpers.is_empty());
        assert_eq!(calls.lines().count(), 2);

        // Type indices have gaps, and one arm alone may exceed the budget.
        let arms = [arm(3, 60_000), arm(7, 30_000), arm(8, 200_000), arm(12, 10)];
        calls.clear();
        super::property_groups(&mut calls, &mut helpers, &arms, "record");
        assert_eq!(
            calls,
            "NativeValue::V3(_)|NativeValue::V7(_) => native_builtin_get_record_3(value, key),\n\
             NativeValue::V8(_) => native_builtin_get_record_8(value, key),\n\
             NativeValue::V12(_) => native_builtin_get_record_12(value, key),\n"
        );
        for (_, arm) in &arms {
            assert_eq!(helpers.matches(arm.as_str()).count(), 1);
        }
        syn::parse_file(&helpers).unwrap();
    }

    #[test]
    fn record_tag_patterns_preserve_holes_and_nonzero_offsets() {
        let tags = (127..=8385).filter(|v| v % 7 != 0).collect::<Vec<_>>();
        let (first, words) = super::record_tag_bitmap(&tags).unwrap();
        for tag in (0usize..=8500).chain([usize::MAX]) {
            let present = words
                .get((tag / 64).wrapping_sub(first))
                .is_some_and(|word| *word & (1u64 << (tag % 64)) != 0);
            assert_eq!(present, tags.binary_search(&tag).is_ok(), "tag {tag}");
        }
        assert!(super::record_tag_pattern(&tags).len() < 3500);
        assert_eq!(super::record_tag_pattern(&[0, 64, 65]), "0 | 64 | 65");
        let sparse = (0..128).map(|i| i * 8192).collect::<Vec<_>>();
        assert!(super::record_tag_bitmap(&sparse).is_none());
    }

    #[test]
    fn adapter_pruning_retains_transitive_dependencies_only() {
        let source = concat!(
            "fn native_box_0(value: A) -> NativeValue { native_check_1(&value) }\n",
            "fn native_try_0(value: &NativeValue) -> Option<A> { None }\n",
            "fn native_box_1(value: B) -> NativeValue { NativeValue::Undefined }\n",
            "fn native_try_1(value: &NativeValue) -> Option<B> { None }\n",
            "#[track_caller] fn native_check_1(value: &NativeValue) -> B { native_try_1(value).unwrap() }\n",
            "fn main() { let _ = native_box_0(A); }\n",
        )
        .to_owned();
        let original_bytes = source.len();
        let (pruned, metrics) = prune_unused_adapters(source);
        assert!(pruned.contains("fn native_box_0"));
        assert!(pruned.contains("fn native_try_1"));
        assert!(pruned.contains("fn native_check_1"));
        assert!(!pruned.contains("fn native_try_0"));
        assert!(!pruned.contains("fn native_box_1"));
        assert_eq!(metrics.discovered, 5);
        assert_eq!(metrics.retained, 3);
        assert_eq!(original_bytes - pruned.len(), metrics.removed_bytes);
    }
}
