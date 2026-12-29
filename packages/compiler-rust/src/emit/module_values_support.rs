// The CommonJS modules of the program as values: the members of `module`,
// `require` itself, `require.main` and `require.cache`. The program carries
// this when it reads one of them.
#[derive(Clone, Copy)]
enum NativeModuleParent {
    /// The entry module: `module.parent` is null.
    Entry,
    /// Loaded by an ES module: `module.parent` is undefined.
    Import,
    Module(usize),
}
struct NativeModule {
    value: NativeValue,
    filename: &'static str,
    parent: NativeModuleParent,
}
#[derive(Default)]
struct NativeModules {
    loaded: std::collections::BTreeMap<usize, NativeModule>,
    /// Who asked for a module that has not started yet.
    requesters: std::collections::BTreeMap<usize, usize>,
    files: std::collections::BTreeMap<&'static str, usize>,
    json: std::collections::BTreeMap<String, NativeValue>,
    cache: Option<NativeValue>,
    prototype: Option<NativeValue>,
    load: Option<NativeValue>,
}
thread_local! {
    static NATIVE_MODULES: std::cell::RefCell<NativeModules> = std::cell::RefCell::default();
}
fn clear_native_modules() {
    let modules = NATIVE_MODULES.with(std::cell::RefCell::take);
    drop(modules);
}

/// The files of the program's modules by index, and the function that loads
/// one of them, or a builtin module, by name.
fn native_module_link(files: &'static [&'static str], load: NativeValue) {
    NATIVE_MODULES.with(|modules| {
        let mut modules = modules.borrow_mut();
        modules.files = files.iter().enumerate().map(|(index, file)| (*file, index)).collect();
        modules.load = native_value_is_function(&load).then_some(load);
    });
}

fn native_required_modules() -> NativeValue {
    NATIVE_MODULES.with(|modules| {
        modules
            .borrow_mut()
            .cache
            .get_or_insert_with(|| {
                NativeValue::Object(runtime::Gc::new(NativeMap {
                    null_prototype: true,
                    symbol_properties: None,
                    entries: Vec::new(),
                    hash_index: NativeHashIndex::default(),
                }))
            })
            .clone()
    })
}

fn native_module_prototype() -> NativeValue {
    if let Some(value) = NATIVE_MODULES.with(|modules| modules.borrow().prototype.clone()) {
        return value;
    }
    let prototype = native_literal_object(vec![(
        runtime::string("constructor"),
        NativeValue::Host("module", "Module"),
    )]);
    for name in ["require", "load", "_compile"] {
        native_value_set(prototype.clone(), runtime::string(name), NativeValue::Host("module", name));
    }
    for name in ["isPreloading", "parent"] {
        native_define_ordinary_accessor(
            prototype.clone(),
            NativeValue::String(runtime::string(name)),
            NativeValue::Host("module property", name),
            NativeValue::Undefined,
            NativeValue::Boolean(false),
            NativeValue::Boolean(true),
        );
    }
    NATIVE_MODULES.with(|modules| modules.borrow_mut().prototype = Some(prototype.clone()));
    prototype
}

fn native_module_store(value: &NativeValue) -> Option<runtime::Gc<NativeRecordData>> {
    match value {
        NativeValue::Object(store) | NativeValue::Record(_, store) => Some(store.clone()),
        _ => None,
    }
}

fn native_module_loaded_value(index: usize) -> Option<(NativeValue, &'static str)> {
    NATIVE_MODULES.with(|modules| {
        modules.borrow().loaded.get(&index).map(|module| (module.value.clone(), module.filename))
    })
}

fn native_module_children(parent: usize) -> Option<runtime::JsArray<NativeValue>> {
    let (module, _) = native_module_loaded_value(parent)?;
    match native_value_get(module, runtime::string("children")) {
        NativeValue::Array(children) => Some(children),
        _ => None,
    }
}

fn native_module_adopt(parent: usize, child: &NativeValue) {
    if let Some(children) = native_module_children(parent)
        && !runtime::array_values(&children).iter().any(|value| native_value_eq(value, child))
    {
        runtime::array_push(&children, child.clone());
    }
}

/// A `require` of the module `child` is about to run. Whether the module has
/// to start again, because it was deleted from `require.cache`.
fn native_module_request(parent: f64, child: f64) -> bool {
    let child = child as usize;
    let parent = (parent >= 0.0).then_some(parent as usize);
    let ask = || {
        NATIVE_MODULES.with(|modules| {
            let mut modules = modules.borrow_mut();
            match parent {
                Some(parent) => modules.requesters.insert(child, parent),
                None => modules.requesters.remove(&child),
            };
        });
    };
    let Some((module, filename)) = native_module_loaded_value(child) else {
        ask();
        return false;
    };
    let key = runtime::string(filename);
    let cache = native_required_modules();
    if !native_value_has_own(cache.clone(), key.clone()) {
        ask();
        return true;
    }
    if !native_value_eq(&native_value_get(cache, key), &module) {
        runtime::throw_error_code(
            "js-rust: a module replaced in require.cache is not ported".into(),
            "JSR1031",
        );
    }
    if let Some(parent) = parent {
        native_module_adopt(parent, &module);
    }
    false
}

/// A module started: give its `module` object the members Node has.
fn native_module_register(index: f64, value: NativeValue, filename: &'static str, entry: bool) {
    let index = index as usize;
    let Some(store) = native_module_store(&value) else { return };
    let path = std::path::Path::new(filename);
    let folder = path.parent().and_then(std::path::Path::to_str).unwrap_or("");
    let paths = path
        .parent()
        .into_iter()
        .flat_map(std::path::Path::ancestors)
        .filter(|folder| folder.file_name().is_none_or(|name| name != "node_modules"))
        .filter_map(|folder| folder.join("node_modules").to_str().map(|path| NativeValue::String(runtime::string(path))))
        .collect();
    let exports = native_value_get(value.clone(), runtime::string("exports"));
    let entries = [
        ("id", NativeValue::String(runtime::string(if entry { "." } else { filename }))),
        ("path", NativeValue::String(runtime::string(folder))),
        ("exports", exports),
        ("filename", NativeValue::String(runtime::string(filename))),
        ("loaded", NativeValue::Boolean(false)),
        ("children", NativeValue::Array(runtime::array_new(Vec::new()))),
        ("paths", NativeValue::Array(runtime::array_new(paths))),
    ]
    .into_iter()
    .map(|(name, value)| (runtime::string(name), value))
    .collect();
    store.with_mut(|data| {
        data.entries = entries;
        data.hash_index = NativeHashIndex::default();
    });
    native_set_instance_prototype(&store, native_module_prototype());
    let parent = NATIVE_MODULES.with(|modules| {
        let mut modules = modules.borrow_mut();
        let parent = match modules.requesters.remove(&index) {
            Some(parent) => NativeModuleParent::Module(parent),
            None if entry => NativeModuleParent::Entry,
            None => NativeModuleParent::Import,
        };
        modules.loaded.insert(index, NativeModule { value: value.clone(), filename, parent });
        parent
    });
    if let NativeModuleParent::Module(parent) = parent {
        native_module_adopt(parent, &value);
    }
    native_value_set(native_required_modules(), runtime::string(filename), value);
}

fn native_module_finish(index: f64, completed: bool) {
    let index = index as usize;
    if completed {
        if let Some((module, _)) = native_module_loaded_value(index) {
            native_value_set(module, runtime::string("loaded"), NativeValue::Boolean(true));
        }
        return;
    }
    // A module that threw leaves no trace, so the next `require` runs it again.
    let Some(module) = NATIVE_MODULES.with(|modules| modules.borrow_mut().loaded.remove(&index)) else {
        return;
    };
    if let Some(cache) = native_module_store(&native_required_modules()) {
        cache.with_mut(|data| native_remove_property(data, &runtime::string(module.filename)));
    }
    if let NativeModuleParent::Module(parent) = module.parent
        && let Some(children) = native_module_children(parent)
        && let Some(position) = runtime::array_values(&children)
            .iter()
            .position(|value| native_value_eq(value, &module.value))
    {
        runtime::array_splice(&children, position as f64, 1.0);
    }
}

/// `require.main`: undefined when an ES module started the program.
fn native_module_main() -> NativeValue {
    NATIVE_MODULES.with(|modules| {
        modules
            .borrow()
            .loaded
            .values()
            .find(|module| matches!(module.parent, NativeModuleParent::Entry))
            .map_or(NativeValue::Undefined, |module| module.value.clone())
    })
}

/// The properties a function of this file starts with.
fn native_module_host_entries(owner: &'static str, file: &'static str) -> Vec<(runtime::JsString, NativeValue)> {
    if owner != "require" {
        return Vec::new();
    }
    let extensions = [".js", ".json", ".node"]
        .into_iter()
        .map(|name| (runtime::string(name), NativeValue::Host("require.extensions", name)))
        .collect();
    [
        ("resolve", NativeValue::Host("require.resolve", file)),
        ("main", native_module_main()),
        ("extensions", native_literal_object(extensions)),
        ("cache", native_required_modules()),
    ]
    .into_iter()
    .map(|(name, value)| (runtime::string(name), value))
    .collect()
}

fn native_module_host_call(
    owner: &'static str,
    name: &'static str,
    receiver: &NativeValue,
    args: &[NativeValue],
) -> Option<NativeValue> {
    let own = || {
        let store = native_module_store(receiver)?;
        NATIVE_MODULES.with(|modules| {
            modules
                .borrow()
                .loaded
                .values()
                .find(|module| native_module_store(&module.value).is_some_and(|value| value.ptr_eq(&store)))
                .map(|module| (module.filename, module.parent))
        })
    };
    Some(match (owner, name) {
        ("require", file) => native_module_require(file, args),
        ("require.resolve", file) => {
            if !matches!(args.get(1), None | Some(NativeValue::Undefined)) {
                native_host_unported("require", "resolve with options");
            }
            let request = native_module_request_text(args, "request");
            NativeValue::String(runtime::string(&native_module_resolve(file, &request)))
        }
        ("module", "require") => match own() {
            Some((file, _)) => native_module_require(file, args),
            None => native_host_unported("module", "require of another object"),
        },
        ("module property", "parent") => match own()?.1 {
            NativeModuleParent::Entry => NativeValue::Null,
            NativeModuleParent::Import => NativeValue::Undefined,
            NativeModuleParent::Module(parent) => {
                native_module_loaded_value(parent).map_or(NativeValue::Undefined, |(module, _)| module)
            }
        },
        ("module property", "isPreloading") => NativeValue::Boolean(false),
        _ => return None,
    })
}

fn native_module_request_text(args: &[NativeValue], name: &str) -> String {
    match args.first() {
        Some(NativeValue::String(text)) if !text.is_empty() => text.to_utf8_lossy().to_owned(),
        Some(NativeValue::String(_)) => runtime::throw_type_error_code(
            format!("The argument '{name}' must be a non-empty string. Received ''"),
            "ERR_INVALID_ARG_VALUE",
        ),
        value => runtime::throw_type_error_code(
            format!(
                "The \"{name}\" argument must be of type string. Received {}",
                native_util_inherits_received(value.unwrap_or(&NativeValue::Undefined))
            ),
            "ERR_INVALID_ARG_TYPE",
        ),
    }
}

fn native_module_resolve(file: &str, request: &str) -> String {
    let linked = |path: &str| NATIVE_MODULES.with(|modules| modules.borrow().files.contains_key(path));
    match runtime::module_resolve(request, file, &linked) {
        runtime::ModuleTarget::Builtin(name) | runtime::ModuleTarget::File(name) => name,
        runtime::ModuleTarget::Rejected(code, message) => runtime::throw_error_code(message, code),
        runtime::ModuleTarget::Missing => native_module_missing(request, file),
    }
}

/// Node's MODULE_NOT_FOUND error, with the modules that led to the request.
fn native_module_missing(request: &str, file: &str) -> ! {
    let mut stack = vec![file.to_owned()];
    NATIVE_MODULES.with(|modules| {
        let modules = modules.borrow();
        let mut current = modules.files.get(file).and_then(|index| modules.loaded.get(index));
        while let Some(module) = current {
            let NativeModuleParent::Module(parent) = module.parent else { break };
            current = modules.loaded.get(&parent);
            if let Some(module) = current {
                if stack.iter().any(|file| file == module.filename) {
                    break;
                }
                stack.push(module.filename.to_owned());
            }
        }
    });
    let message = format!("Cannot find module '{request}'\nRequire stack:\n- {}", stack.join("\n- "));
    let error = native_caught(runtime::caught_value(runtime::error_new_code(
        "Error",
        runtime::string(&message),
        "MODULE_NOT_FOUND",
    )));
    let stack = stack.iter().map(|file| NativeValue::String(runtime::string(file))).collect();
    native_value_set(
        error.clone(),
        runtime::string("requireStack"),
        NativeValue::Array(runtime::array_new(stack)),
    );
    runtime::throw_value(error)
}

/// `require(request)` in the module at `file`, through a function value.
fn native_module_require(file: &'static str, args: &[NativeValue]) -> NativeValue {
    let request = native_module_request_text(args, "id");
    let target = native_module_resolve(file, &request);
    let (linked, parent, load) = NATIVE_MODULES.with(|modules| {
        let modules = modules.borrow();
        (
            modules.files.contains_key(target.as_str()),
            modules.files.get(file).map_or(-1.0, |index| *index as f64),
            modules.load.clone(),
        )
    });
    if !linked && target.ends_with(".json") {
        return native_module_json(target);
    }
    let Some(load) = load else {
        native_host_unported("require", "a module named at run time");
    };
    native_value_call(
        load,
        vec![NativeValue::String(runtime::string(&target)), NativeValue::Number(parent)],
        "require",
    )
}

/// A JSON file outside the program, read when it is first required.
fn native_module_json(path: String) -> NativeValue {
    if let Some(value) = NATIVE_MODULES.with(|modules| modules.borrow().json.get(&path).cloned()) {
        return value;
    }
    let text = runtime::fs_read_file_encoded(&runtime::string(&path), &runtime::string("utf8"));
    let text = runtime::string(text.to_utf8_lossy().trim_start_matches('\u{feff}'));
    let value = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        runtime::native_json_parse(vec![NativeValue::String(text)])
    })) {
        Ok(value) => value,
        Err(payload) => {
            let error = native_caught(runtime::caught_from_panic(payload));
            let message = native_value_string(native_value_get(error.clone(), runtime::string("message")));
            native_value_set(
                error.clone(),
                runtime::string("message"),
                NativeValue::String(runtime::string(&format!("{path}: {}", message.to_utf8_lossy()))),
            );
            runtime::throw_value(error)
        }
    };
    NATIVE_MODULES.with(|modules| modules.borrow_mut().json.insert(path, value.clone()));
    value
}
