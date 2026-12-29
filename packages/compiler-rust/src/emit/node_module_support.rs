// The exports of Node's builtin modules. A namespace object holds every name
// the pinned Node release has: recorded constants carry their value, and a
// member without a native implementation refuses instead of reading undefined.
thread_local! { static NATIVE_NODE_OBJECTS: std::cell::RefCell<Vec<(String, NativeValue)>> = const { std::cell::RefCell::new(Vec::new()) }; }

fn native_node_object(text: &str, path: &str) -> Option<NativeValue> {
    if let Some(value) = NATIVE_NODE_OBJECTS.with(|slots| {
        slots.borrow().iter().find(|(name, _)| name == path).map(|(_, value)| value.clone())
    }) {
        return Some(value);
    }
    let (null_prototype, lines) = native_node_section(text, path)?;
    let entries = lines
        .filter_map(|line| line.split_once('='))
        .filter_map(|(name, value)| {
            Some((runtime::string(name), native_node_constant(text, path, name, value)?))
        })
        .collect();
    let value = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }));
    NATIVE_NODE_OBJECTS.with(|slots| slots.borrow_mut().push((path.to_owned(), value.clone())));
    Some(value)
}

fn native_node_section<'a>(text: &'a str, path: &str) -> Option<(bool, impl Iterator<Item = &'a str>)> {
    let mut lines = text.lines();
    let flags = lines.find_map(|line| line.strip_prefix('[')?.strip_prefix(path)?.strip_prefix(']'))?;
    // System constants were recorded on Linux.
    if flags.contains(" linux") && !cfg!(target_os = "linux") {
        return None;
    }
    Some((flags.contains(" null"), lines.take_while(|line| !line.starts_with('['))))
}

fn native_node_constant(text: &str, path: &str, name: &str, value: &str) -> Option<NativeValue> {
    let (kind, content) = value.split_at(1);
    match kind {
        "#" => content.parse().ok().map(NativeValue::Number),
        "\"" => Some(NativeValue::String(runtime::string(content))),
        "!" => Some(NativeValue::Boolean(content == "true")),
        "{" => native_node_object(text, &format!("{path}.{name}")),
        _ if content == "null" => Some(NativeValue::Null),
        _ => Some(NativeValue::Undefined),
    }
}

fn native_error_monitor() -> runtime::JsSymbol {
    thread_local! {
        static MONITOR: runtime::JsSymbol = runtime::symbol_new(&runtime::string("events.errorMonitor"));
    }
    MONITOR.with(Clone::clone)
}

fn native_node_module_constant(module: &str, member: &str) -> Option<NativeValue> {
    match (module, member) {
        ("events", "errorMonitor") => return Some(NativeValue::Symbol(native_error_monitor())),
        ("events", "captureRejectionSymbol") => return Some(NativeValue::Symbol(runtime::symbol_for(&runtime::string("nodejs.rejection")))),
        ("fs", _) if native_fs_function(member).is_some() => return native_fs_function(member),
        _ if native_node_function(module, member).is_some() => return native_node_function(module, member),
        ("util", "inspect") => return Some(NativeValue::Host("util", "inspect")),
        ("util", "format") => return Some(NativeValue::Host("util", "format")),
        ("util", "formatWithOptions") => return Some(NativeValue::Host("util", "formatWithOptions")),
        ("os", "EOL") => return Some(NativeValue::String(runtime::string(if cfg!(windows) { "\r\n" } else { "\n" }))),
        ("os", "devNull") => return Some(NativeValue::String(runtime::string(if cfg!(windows) { "\\.\nul" } else { "/dev/null" }))),
        ("zlib", "constants") => return Some(native_zlib_constants()),
        ("perf_hooks", "performance") => return Some(native_performance_value()),
        ("fs/promises", "constants") => {
            return native_node_object(native_node_module_values(module), "fs.constants");
        }
        ("zlib", _) => {
            if let Some((_, value)) = NATIVE_ZLIB_CONSTANTS.iter().find(|(name, _)| *name == member) {
                return Some(NativeValue::Number(*value));
            }
        }
        _ => {}
    }
    let text = native_node_module_values(module);
    let (_, mut lines) = native_node_section(text, module)?;
    let value = lines.find_map(|line| line.split_once('=').filter(|(name, _)| *name == member))?.1;
    native_node_constant(text, module, member, value)
}

fn native_node_module_member(module: &str, member: &str) -> NativeValue {
    native_node_module_constant(module, member).unwrap_or_else(|| {
        runtime::throw_error_code(format!("js-rust: {module}.{member} is not ported"), "JSR1031")
    })
}

/// Give a namespace object Node's members in Node's order. `refuse` throws for
/// the member named by its first argument.
fn native_complete_namespace(module: &str, namespace: &NativeValue, refuse: NativeValue) {
    let names = native_node_module_exports(module);
    let NativeValue::Object(object) = namespace else { return };
    if names.is_empty() { return; }
    let mut own = object.with(|data| data.entries.clone());
    let mut entries = Vec::new();
    let mut unported = Vec::new();
    let mut hidden = Vec::new();
    for name in names.split(' ') {
        let shown = name.trim_start_matches('-');
        let member = shown.trim_end_matches('=');
        let key = runtime::string(member);
        let value = if let Some(index) = own.iter().position(|(name, _)| *name == key) {
            own.remove(index).1
        } else if let Some(value) = native_node_module_constant(module, member) {
            value
        } else if matches!((module, member), ("path", "posix") | ("path/win32", "win32") | ("assert/strict", "strict")) {
            namespace.clone()
        } else {
            let refused = native_bind(refuse.clone(), vec![
                NativeValue::Undefined,
                NativeValue::String(runtime::string(&format!("{module}.{member}"))),
            ]);
            if member != shown {
                unported.push((key.clone(), refused));
                NativeValue::Undefined
            } else {
                refused
            }
        };
        if shown != name { hidden.push((key.clone(), value.clone())); }
        entries.push((key, value));
    }
    entries.append(&mut own);
    object.with_mut(|data| {
        data.entries = entries;
        data.hash_index = NativeHashIndex::default();
    });
    for (key, value) in hidden {
        native_define_ordinary_data_descriptor(namespace, &key, runtime::DataDescriptor {
            value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    for (key, refused) in unported {
        native_define_ordinary_getter(namespace.clone(), NativeValue::String(key), refused, NativeValue::Boolean(true), NativeValue::Boolean(true));
    }
}
