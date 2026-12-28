// `fs.Dir`: what opendir gives. The entries are read when it opens; the
// handle hands them out one by one until it is closed.
thread_local! { static NATIVE_DIR: std::cell::RefCell<Option<(runtime::JsSymbol, NativeValue)>> = const { std::cell::RefCell::new(None) }; }

/// The symbol a directory keeps its entries under, and the prototype.
fn native_dir_class() -> (runtime::JsSymbol, NativeValue) {
    if let Some(class) = NATIVE_DIR.with(|slot| slot.borrow().clone()) {
        return class;
    }
    let prototype = native_literal_object(Vec::new());
    let class = (runtime::symbol_new(&runtime::string("handle")), prototype.clone());
    NATIVE_DIR.with(|slot| *slot.borrow_mut() = Some(class.clone()));
    for (name, member) in [
        ("constructor", NativeValue::Host("fs", "Dir")),
        ("read", NativeValue::Host("Dir", "read")),
        ("readSync", NativeValue::Host("Dir", "readSync")),
        ("close", NativeValue::Host("Dir", "close")),
        ("closeSync", NativeValue::Host("Dir", "closeSync")),
        ("entries", NativeValue::Host("Dir", "entries")),
    ] {
        native_define_ordinary_data_descriptor(&prototype, &runtime::string(name), runtime::DataDescriptor {
            value: Some(member), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    native_dir_hide(
        &prototype,
        runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator),
        NativeValue::Host("Dir", "entries"),
    );
    class
}

/// A symbol property that inspection does not show.
fn native_dir_hide(target: &NativeValue, symbol: runtime::JsSymbol, value: NativeValue) {
    native_value_symbol_define(target.clone(), symbol, runtime::DataDescriptor {
        value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
    });
}

fn native_dir_open(path: runtime::JsString) -> NativeValue {
    let (symbol, prototype) = native_dir_class();
    // The last entry comes first, so that reading one takes it off the end.
    let entries = runtime::fs_opendir(&path)
        .into_iter()
        .rev()
        .map(|entry| native_dirent(&path, &entry))
        .collect();
    let directory = native_set_object_prototype(native_literal_object(Vec::new()), prototype);
    native_define_ordinary_data_descriptor(&directory, &runtime::string("path"), runtime::DataDescriptor {
        value: Some(NativeValue::String(path)), writable: Some(false), enumerable: Some(false), configurable: Some(true),
    });
    native_dir_hide(&directory, symbol, NativeValue::Array(runtime::array_new(entries)));
    directory
}

/// What a directory still has to give. `None` once it is closed.
fn native_dir_entries(directory: &NativeValue) -> Option<runtime::JsArray<NativeValue>> {
    match native_value_symbol_get(directory.clone(), native_dir_class().0) {
        NativeValue::Array(entries) => Some(entries),
        NativeValue::Null => None,
        _ => runtime::throw_type_error("Illegal invocation".into()),
    }
}

fn native_dir_step(directory: &NativeValue, close: bool) -> NativeValue {
    let Some(entries) = native_dir_entries(directory) else {
        runtime::throw_error_code("Directory handle was closed".into(), "ERR_DIR_CLOSED");
    };
    if close {
        native_dir_hide(directory, native_dir_class().0, NativeValue::Null);
        return NativeValue::Undefined;
    }
    let left = runtime::array_len(&entries);
    if left == 0.0 {
        return NativeValue::Null;
    }
    let entry = runtime::array_get(&entries, left - 1.0);
    runtime::array_set_length(&entries, left - 1.0);
    entry
}

fn native_dir_call(name: &str, directory: NativeValue, callback: NativeValue) -> NativeValue {
    let close = name.starts_with("close");
    match name {
        "readSync" | "closeSync" => native_dir_step(&directory, close),
        "entries" => {
            native_dir_entries(&directory);
            let iterator = native_literal_object(Vec::new());
            for name in ["next", "return"] {
                native_define_ordinary_data_descriptor(&iterator, &runtime::string(name), runtime::DataDescriptor {
                    value: Some(NativeValue::Host("Dir iterator", name)),
                    writable: Some(true),
                    enumerable: Some(false),
                    configurable: Some(true),
                });
            }
            native_dir_hide(&iterator, native_dir_class().0, directory);
            native_dir_hide(
                &iterator,
                runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator),
                NativeValue::IteratorIdentity,
            );
            iterator
        }
        _ if matches!(callback, NativeValue::Undefined) => {
            NativeValue::Promise(runtime::promise_from_sync(move || native_dir_step(&directory, close)))
        }
        _ => {
            if !native_value_is_function(&callback) {
                native_fs_invalid("callback", "of type function", &callback);
            }
            let step = native_dir_step(&directory, close);
            runtime::async_work(|| (), move |_| {
                let args = if close { vec![NativeValue::Null] } else { vec![NativeValue::Null, step] };
                native_value_call(callback, args, "callback");
            });
            NativeValue::Undefined
        }
    }
}

/// The generator behind `for await (const entry of directory)`, which closes
/// the directory when it ends.
fn native_dir_iterate(name: &str, iterator: &NativeValue, value: NativeValue) -> NativeValue {
    let symbol = native_dir_class().0;
    let directory = native_value_symbol_get(iterator.clone(), symbol.clone());
    let iterator = iterator.clone();
    let advance = name == "next";
    NativeValue::Promise(runtime::promise_from_sync(move || {
        let finished = matches!(directory, NativeValue::Undefined);
        if advance && !finished {
            let entry = native_dir_step(&directory, false);
            if !matches!(entry, NativeValue::Null) {
                return native_iterator_result(entry, false);
            }
        }
        if !finished {
            native_dir_hide(&iterator, symbol, NativeValue::Undefined);
            if native_dir_entries(&directory).is_some() {
                native_dir_step(&directory, true);
            }
        }
        native_iterator_result(if advance { NativeValue::Undefined } else { value }, true)
    }))
}
