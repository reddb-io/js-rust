// Functions and objects the host provides, read as values: `process.cwd`,
// `performance` and `AbortController`. A host function carries its owner and
// name; one without a native implementation throws when it is called.
thread_local! {
    static NATIVE_HOST_PROPERTIES: std::cell::RefCell<Vec<((&'static str, &'static str), runtime::Gc<NativeRecordData>)>> = const { std::cell::RefCell::new(Vec::new()) };
    static NATIVE_PERFORMANCE: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}

fn clear_native_host_values() {
    native_clear_stream_prototypes();
    clear_native_modules();
    // Both namespace singletons own a traced object until program shutdown.
    NATIVE_HTTP2_CONSTANTS_VALUE.with(|slot| slot.borrow_mut().take());
    NATIVE_WEBASSEMBLY.with(|slot| slot.borrow_mut().take());
    NATIVE_DIRENT.with(|slot| *slot.borrow_mut() = None);
    NATIVE_DIR.with(|slot| *slot.borrow_mut() = None);
    NATIVE_HOST_PROPERTIES.with(|slots| slots.borrow_mut().clear());
    NATIVE_PERFORMANCE.with(|slot| *slot.borrow_mut() = None);
    NATIVE_PROCESS_STREAMS.with(|slots| *slots.borrow_mut() = [None, None]);
    NATIVE_PROCESS_STDIN.with(|slot| *slot.borrow_mut() = None);
    NATIVE_STDIN_DATA_LISTENERS.with(|slots| slots.borrow_mut().clear());
    // EOF can leave keypress listeners registered without a final key event.
    NATIVE_KEYPRESS.with(|state| *state.borrow_mut() = NativeKeypress::default());
}

fn native_host_unported(owner: &str, name: &str) -> ! {
    let owner = owner.trim_end_matches(" property");
    let path = if owner == "globalThis" { name.to_owned() } else { format!("{owner}.{name}") };
    runtime::throw_error_code(format!("js-rust: {path} is not ported"), "JSR1031")
}

fn native_host_properties(owner: &'static str, name: &'static str) -> runtime::Gc<NativeRecordData> {
    let find = |slots: &Vec<((&str, &str), runtime::Gc<NativeRecordData>)>| {
        slots.iter().find(|(key, _)| *key == (owner, name)).map(|(_, store)| store.clone())
    };
    if let Some(store) = NATIVE_HOST_PROPERTIES.with(|slots| find(&slots.borrow())) {
        return store;
    }
    let store = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: match (owner, name) {
            ("util", "inspect") => native_inspect_entries(),
            _ => native_module_host_entries(owner, name),
        },
        hash_index: NativeHashIndex::default(),
    });
    NATIVE_HOST_PROPERTIES.with(|slots| slots.borrow_mut().push(((owner, name), store.clone())));
    store
}

/// A property of a host function other than the ones every function has.
fn native_host_property(owner: &'static str, name: &'static str, key: &runtime::JsString) -> Option<NativeValue> {
    let own = native_host_properties(owner, name).with(|data| {
        data.entries.iter().find(|(entry, _)| entry == key).map(|(_, value)| value.clone())
    });
    if own.is_some() {
        return own;
    }
    let function = |owner, name| Some(NativeValue::Host(owner, name));
    if let Some(value) = native_node_function_property(owner, name, key) {
        return Some(value);
    }
    match (owner, name, key.well_formed_utf8()?) {
        ("process.hrtime", _, "name") => Some(NativeValue::String(runtime::string("hrtimeBigInt"))),
        ("process", "cwd" | "chdir" | "umask", "name") => {
            let (first, rest) = name.split_at(1);
            Some(NativeValue::String(runtime::string(&format!("wrapped{}{rest}", first.to_uppercase()))))
        }
        ("require", _, "name") => Some(NativeValue::String(runtime::string("require"))),
        ("require.resolve", _, "name") => Some(NativeValue::String(runtime::string("resolve"))),
        ("require", _, "length") | ("module", "require", "length") => Some(NativeValue::Number(1.0)),
        ("require.resolve", _, "length") => Some(NativeValue::Number(2.0)),
        (_, _, "name") => Some(NativeValue::String(runtime::string(name))),
        ("process", _, "length") => Some(NativeValue::Number(match name {
            "emitWarning" => 4.0,
            "kill" => 2.0,
            "nextTick" | "hrtime" | "exit" | "umask" | "cpuUsage" | "chdir" => 1.0,
            _ => 0.0,
        })),
        ("performance", "mark" | "measure", "length") => Some(NativeValue::Number(1.0)),
        ("globalThis", "structuredClone", "length") => Some(NativeValue::Number(1.0)),
        ("fs", _, "length") => NATIVE_FS_FUNCTIONS
            .iter()
            .find(|(member, _)| *member == name)
            .map(|(_, length)| NativeValue::Number(*length)),
        ("util", _, "length") => Some(NativeValue::Number(match name {
            "inspect" => 2.0,
            "formatWithOptions" => 1.0,
            _ => 0.0,
        })),
        ("DataView.prototype", _, "length") => Some(NativeValue::Number(if name.starts_with("set") { 2.0 } else { 1.0 })),
        ("Array.prototype", "copyWithin" | "toSpliced" | "with", "length") => Some(NativeValue::Number(2.0)),
        ("Array.prototype", "fill" | "reduceRight" | "toSorted", "length") => Some(NativeValue::Number(1.0)),
        ("String.prototype", "toLocaleLowerCase" | "toLocaleUpperCase", "length") => Some(NativeValue::Number(0.0)),
        ("String.prototype", "replaceAll", "length") => Some(NativeValue::Number(2.0)),
        ("String.prototype", _, "length") => Some(NativeValue::Number(1.0)),
        ("Object.prototype", _, "length") => {
            Some(NativeValue::Number(if name.starts_with("__define") { 2.0 } else { 1.0 }))
        }
        ("AbortSignal", "addEventListener" | "removeEventListener", "length") => {
            Some(NativeValue::Number(2.0))
        }
        ("Readable.prototype" | "Writable.prototype" | "Transform.prototype" | "PassThrough.prototype" | "ReadStream.prototype" | "WriteStream.prototype" | "Zlib.prototype", _, "length") => {
            Some(NativeValue::Number(match name {
                "params" | "_processChunk" => 3.0,
                "flush" => 2.0,
                "_flush" => 1.0,
                "_transform" | "_write" | "end" => 3.0,
                "destroy" | "_destroy" | "push" | "unshift" | "pipe" => 2.0,
                "write" if owner == "Writable.prototype" => 3.0,
                "_writev" => 2.0,
                "_construct" | "close" => 1.0,
                "read" | "_final" | "_read" | "setEncoding" | "setDefaultEncoding" | "unpipe" => 1.0,
                _ => 0.0,
            }))
        }
        (_, _, "length") => Some(NativeValue::Number(0.0)),
        ("process", "hrtime", "bigint") => function("process.hrtime", "bigint"),
        ("fs", "realpath" | "realpathSync", "native") => function("fs", name),
        ("fs", "Dirent", "prototype") => Some(native_dirent_class().1),
        ("fs", "Dir", "prototype") => Some(native_dir_class().1),
        ("process", "memoryUsage", "rss") => function("process.memoryUsage", "rss"),
        ("globalThis", "Iterator", "prototype") => Some(native_iterator_prototype_value()),
        ("globalThis", "AbortController", "prototype") => {
            let store = native_host_properties("AbortController", "prototype");
            let prototype = NativeValue::Object(store);
            if !native_value_has_own(prototype.clone(), runtime::string("constructor")) {
                native_define_ordinary_data_descriptor(&prototype, &runtime::string("constructor"), runtime::DataDescriptor {
                    value: Some(NativeValue::Host(owner, name)),
                    writable: Some(true),
                    enumerable: Some(false),
                    configurable: Some(true),
                });
            }
            Some(prototype)
        }
        (_, _, "call") => Some(NativeValue::FunctionCall),
        (_, _, "apply") => Some(NativeValue::WebConstructor(39)),
        _ => native_function_inherited(&NativeValue::Host(owner, name), key),
    }
}

fn native_host_call(
    owner: &'static str,
    name: &'static str,
    receiver: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    if let Some(value) = native_module_host_call(owner, name, &receiver, &args) {
        return value;
    }
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    match (owner, name) {
        (
            "internal/streams" | "Readable" | "Writable" | "Duplex" | "Readable async iterator" | "WritableState"
            | "get ReadableState" | "set ReadableState" | "get WritableState" | "set WritableState"
            | "Readable.prototype" | "get Readable.prototype" | "set Readable.prototype"
            | "Writable.prototype" | "get Writable.prototype" | "set Writable.prototype"
            | "Duplex.prototype" | "get Duplex.prototype" | "set Duplex.prototype"
            | "Transform.prototype" | "PassThrough.prototype"
            | "ReadStream.prototype" | "get ReadStream.prototype" | "set ReadStream.prototype"
            | "WriteStream.prototype" | "get WriteStream.prototype" | "set WriteStream.prototype"
            | "Zlib.prototype" | "get Zlib.prototype" | "set Zlib.prototype",
            _,
        ) => native_stream_host_call(owner, name, receiver, args),
        ("DataView.prototype", _) => native_data_view_call(name, &receiver, &args),
        ("AbortSignal", _) => {
            let NativeValue::AbortSignal(signal) = &receiver else {
                runtime::throw_type_error("Illegal invocation".into());
            };
            native_abort_signal_call(signal, name, &args)
        }
        ("fs", _) => native_fs_value_call(name, args),
        ("util", "inspect" | "format" | "formatWithOptions") => native_util_text(name, &args),
        ("util.promisify", _) => native_promisify_settle(args),
        ("ChildProcess", _) => native_child_method_call(name, receiver, args),
        ("Dirent", _) => native_dirent_is(name, &receiver),
        ("Dir", _) => native_dir_call(name, receiver, argument(0)),
        ("Dir iterator", _) => native_dir_iterate(name, &receiver, argument(0)),
        ("String.prototype", _) => native_string_host_call(name, receiver, args),
        ("Array.prototype", _) => native_array_host_call(name, receiver, args),
        ("util.inspect", _) => native_inspect_stylize(name == "stylizeWithColor", argument(0), argument(1)),
        ("Object.prototype", _) => {
            native_legacy_accessor_call(name, receiver, argument(0), argument(1))
        }
        ("process", "cwd") => NativeValue::String(runtime::process_cwd()),
        ("process", "chdir") => {
            let NativeValue::String(directory) = argument(0) else {
                native_fs_invalid("directory", "of type string", &argument(0));
            };
            runtime::process_chdir(&directory);
            NativeValue::Undefined
        }
        ("process", "umask") => match argument(0) {
            NativeValue::Undefined => NativeValue::Number(runtime::process_umask(-1.0)),
            NativeValue::Number(mask) if mask >= 0.0 => NativeValue::Number(runtime::process_umask(mask)),
            _ => native_host_unported(owner, "umask with a mask that is not a number"),
        },
        ("process", "uptime") => NativeValue::Number(runtime::process_uptime()),
        ("process", "hrtime") => native_process_hrtime(argument(0)),
        ("process.hrtime", "bigint") => NativeValue::BigInt(runtime::process_hrtime_bigint()),
        ("process", "cpuUsage") if matches!(argument(0), NativeValue::Undefined) => native_process_cpu_usage(),
        ("process", "emitWarning") => {
            native_process_emit_warning(argument(0), argument(1), argument(2), argument(3));
            NativeValue::Undefined
        }
        ("process", "nextTick") => {
            native_process_next_tick(argument(0), args.into_iter().skip(1).collect());
            NativeValue::Undefined
        }
        ("process", "exit") => match argument(0) {
            NativeValue::Undefined => runtime::process_exit_default(),
            NativeValue::Number(code) => runtime::process_exit(code),
            _ => native_host_unported(owner, "exit with a code that is not a number"),
        },
        ("process", "kill") => match (argument(0), argument(1)) {
            (NativeValue::Number(pid), NativeValue::Undefined) => {
                NativeValue::Boolean(runtime::process_kill_named(pid, &runtime::string("SIGTERM")))
            }
            (NativeValue::Number(pid), NativeValue::Number(signal)) => {
                NativeValue::Boolean(runtime::process_kill_num(pid, signal))
            }
            (NativeValue::Number(pid), NativeValue::String(signal)) => {
                NativeValue::Boolean(runtime::process_kill_named(pid, &signal))
            }
            _ => native_host_unported(owner, "kill with these arguments"),
        },
        ("process property", "exitCode") => match args.into_iter().next() {
            None => runtime::process_exit_code_opt().map_or(NativeValue::Undefined, NativeValue::Number),
            Some(NativeValue::Number(code)) => {
                runtime::process_exit_code_set(code);
                NativeValue::Undefined
            }
            Some(_) => native_host_unported("process", "exitCode with a value that is not a number"),
        },
        ("performance", "now") => NativeValue::Number(runtime::performance_now()),
        ("performance", "markResourceTiming") => NativeValue::Undefined,
        ("globalThis", "structuredClone") => native_structured_clone(argument(0), &mut Vec::new()),
        ("globalThis", "Iterator") => {
            runtime::throw_type_error("Constructor Iterator requires 'new'".into())
        }
        ("get Iterator.prototype", "constructor") => NativeValue::Host("globalThis", "Iterator"),
        ("set Iterator.prototype", "constructor") => {
            // The setter gives the receiver its own property.
            native_define_ordinary_data_descriptor(&receiver, &runtime::string("constructor"), runtime::DataDescriptor {
                value: Some(argument(0)),
                writable: Some(true),
                enumerable: Some(true),
                configurable: Some(true),
            });
            NativeValue::Undefined
        }
        ("globalThis", "AbortController") => runtime::throw_type_error(
            "Class constructor AbortController cannot be invoked without 'new'".into(),
        ),
        _ => native_node_function_call(owner, name, receiver, args),
    }
}

/// A member of an AbortSignal.
fn native_abort_signal_property(
    signal: &runtime::JsAbortSignal<NativeValue>,
    key: &runtime::JsString,
) -> Option<NativeValue> {
    Some(match key.well_formed_utf8()? {
        "aborted" => NativeValue::Boolean(runtime::abort_signal_aborted(signal)),
        "reason" => runtime::abort_signal_reason(signal).unwrap_or(NativeValue::Undefined),
        "onabort" => runtime::abort_signal_handler(signal).unwrap_or(NativeValue::Null),
        "addEventListener" => NativeValue::Host("AbortSignal", "addEventListener"),
        "removeEventListener" => NativeValue::Host("AbortSignal", "removeEventListener"),
        "throwIfAborted" => NativeValue::Host("AbortSignal", "throwIfAborted"),
        "dispatchEvent" => NativeValue::Host("AbortSignal", "dispatchEvent"),
        _ => return None,
    })
}

fn native_abort_signal_call(
    signal: &runtime::JsAbortSignal<NativeValue>,
    name: &'static str,
    args: &[NativeValue],
) -> NativeValue {
    if name == "throwIfAborted" {
        if runtime::abort_signal_aborted(signal) {
            runtime::throw_value(
                runtime::abort_signal_reason(signal).unwrap_or(NativeValue::Undefined),
            );
        }
        return NativeValue::Undefined;
    }
    if name == "dispatchEvent" {
        native_host_unported("AbortSignal.prototype", name);
    }
    if args.len() < 2 {
        runtime::throw_type_error_code(
            "The \"type\" and \"listener\" arguments must be specified".into(),
            "ERR_MISSING_ARGS",
        );
    }
    let callback = args[1].clone();
    let options = args.get(2).cloned().unwrap_or(NativeValue::Undefined);
    let option = |key: &str| match &options {
        NativeValue::Undefined | NativeValue::Null | NativeValue::Boolean(_) => NativeValue::Undefined,
        options => native_value_get(options.clone(), runtime::string(key)),
    };
    // Only `abort` events reach a signal; other types never fire.
    if native_value_string(args[0].clone()) != "abort"
        || matches!(callback, NativeValue::Undefined | NativeValue::Null)
    {
        return NativeValue::Undefined;
    }
    if name == "removeEventListener" {
        runtime::abort_signal_unlisten(signal, &callback, native_value_eq);
        return NativeValue::Undefined;
    }
    if !native_value_is_function(&callback) && !native_value_test(&callback, "objectInstance") {
        runtime::throw_type_error_code(
            format!(
                "The \"listener\" argument must be an instance of EventListener. Received {}",
                native_util_inherits_received(&callback)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    match option("signal") {
        NativeValue::Undefined => {}
        NativeValue::AbortSignal(stop) => {
            if runtime::abort_signal_aborted(&stop) {
                return NativeValue::Undefined;
            }
            let target = signal.downgrade();
            let (removed, traced) = (callback.clone(), callback.clone());
            let token = std::rc::Rc::new(());
            runtime::abort_signal_add_listener(
                &stop,
                std::rc::Rc::as_ptr(&token) as usize,
                std::rc::Rc::new(move |_| {
                    let _identity = &token;
                    if let Some(target) = target.upgrade() {
                        runtime::abort_signal_unlisten(&target, &removed, native_value_eq);
                    }
                }),
                std::rc::Rc::new(move |tracer| traced.trace_native(tracer)),
            );
        }
        _ => runtime::throw_type_error("EventTarget signal must be an AbortSignal".into()),
    }
    runtime::abort_signal_listen(signal, callback, native_value_eq, native_abort_signal_notify);
    NativeValue::Undefined
}

/// Run one `abort` listener. What it throws surfaces on the next tick.
fn native_abort_signal_notify(
    signal: &runtime::JsAbortSignal<NativeValue>,
    listener: NativeValue,
) {
    let receiver = NativeValue::AbortSignal(signal.clone());
    let (target, function) = if native_value_is_function(&listener) {
        (receiver.clone(), listener)
    } else if native_value_test(&listener, "objectInstance") {
        let method = native_value_get(listener.clone(), runtime::string("handleEvent"));
        (listener, method)
    } else {
        return;
    };
    if !native_value_is_function(&function) {
        return;
    }
    let event = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: [
            ("isTrusted", NativeValue::Boolean(true)),
            ("type", NativeValue::String(runtime::string("abort"))),
            ("target", receiver.clone()),
            ("currentTarget", receiver.clone()),
            ("srcElement", receiver),
            ("bubbles", NativeValue::Boolean(false)),
            ("cancelable", NativeValue::Boolean(false)),
            ("composed", NativeValue::Boolean(false)),
            ("defaultPrevented", NativeValue::Boolean(false)),
            ("timeStamp", NativeValue::Number(runtime::performance_now())),
        ]
        .into_iter()
        .map(|(name, value)| (runtime::string(name), value))
        .collect(),
        hash_index: NativeHashIndex::default(),
    }));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        native_value_call_with_this(function, target, vec![event], "abort listener")
    }));
    let surface = |caught: runtime::Caught| {
        runtime::process_next_tick(Box::new(move || runtime::rethrow_caught(caught)));
    };
    match result {
        Err(payload) => surface(runtime::caught_from_panic(payload)),
        Ok(NativeValue::Promise(promise)) => runtime::promise_then(
            &promise,
            Box::new(move |result| {
                if let Err(caught) = result {
                    surface(caught);
                }
            }),
        ),
        Ok(_) => {}
    }
}

/// The reason of an abort that names none.
fn native_abort_reason(name: &str, message: &str) -> NativeValue {
    native_caught(runtime::caught_value(runtime::dom_exception_new(
        runtime::string(message),
        runtime::string(name),
        None,
    )))
}

fn native_host_construct(owner: &'static str, name: &'static str) -> NativeValue {
    match (owner, name) {
        ("globalThis", "AbortController") => native_abort_controller_new(),
        ("globalThis", "Iterator") => runtime::throw_type_error(
            "Abstract class Iterator not directly constructable".into(),
        ),
        _ => runtime::throw_type_error(format!("{owner}.{name} is not a constructor")),
    }
}

/// Members of `%IteratorPrototype%`. `constructor` is an accessor there, which
/// is why Node prints iterators as `Object [Array Iterator] {}`.
fn native_complete_iterator_prototype(prototype: &runtime::Gc<NativeRecordData>) {
    let prototype = NativeValue::Object(prototype.clone());
    native_define_ordinary_accessor(
        prototype.clone(),
        NativeValue::String(runtime::string("constructor")),
        NativeValue::Host("get Iterator.prototype", "constructor"),
        NativeValue::Host("set Iterator.prototype", "constructor"),
        NativeValue::Boolean(false),
        NativeValue::Boolean(true),
    );
    for (symbol, value) in [
        (runtime::WellKnownSymbol::ToStringTag, NativeValue::String(runtime::string("Iterator"))),
        (runtime::WellKnownSymbol::Iterator, NativeValue::IteratorIdentity),
    ] {
        native_value_symbol_define(prototype.clone(), runtime::symbol_well_known(symbol), runtime::DataDescriptor {
            value: Some(value),
            writable: Some(true),
            enumerable: Some(false),
            configurable: Some(true),
        });
    }
}

fn native_host_instanceof(value: &NativeValue, owner: &'static str, name: &'static str) -> bool {
    if (owner, name) == ("globalThis", "Iterator") {
        let expected = native_iterator_prototype_value();
        let mut current = value.clone();
        while !matches!(current, NativeValue::Undefined | NativeValue::Null | NativeValue::Boolean(_)
            | NativeValue::Number(_) | NativeValue::String(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_))
        {
            current = native_value_get_prototype(current);
            if native_value_eq(&current, &expected) {
                return true;
            }
        }
        return false;
    }
    match (owner, name, value) {
        ("globalThis", "AbortController", NativeValue::Object(object)) => object.with(|data| {
            data.entries.iter().any(|(key, value)| {
                key == "abort" && matches!(value, NativeValue::AbortControllerAbort(_))
            })
        }),
        _ => false,
    }
}

/// Give a host object the members Node has, in Node's order.
fn native_complete_host_object(
    owner: &'static str,
    object: &NativeValue,
    data: impl Fn(&str) -> Option<NativeValue>,
) {
    let property: &'static str = if owner == "process" { "process property" } else { "performance property" };
    let NativeValue::Object(store) = object else { return };
    let mut own = store.with(|data| data.entries.clone());
    let mut entries = Vec::new();
    let mut hidden = Vec::new();
    let mut accessors = Vec::new();
    for name in native_node_module_exports(owner).split_ascii_whitespace() {
        let shown = name.trim_start_matches('-');
        let member = shown.trim_end_matches('=');
        // These exist on POSIX hosts only.
        if cfg!(windows) && matches!(member, "getuid" | "geteuid" | "getgid" | "getegid" | "getgroups"
            | "initgroups" | "setgroups" | "setegid" | "seteuid" | "setgid" | "setuid" | "execve") {
            continue;
        }
        let key = runtime::string(member);
        let value = if let Some(index) = own.iter().position(|(name, _)| *name == key) {
            own.remove(index).1
        } else if member == shown {
            NativeValue::Host(owner, member)
        } else if let Some(value) = data(member) {
            value
        } else {
            accessors.push((key.clone(), NativeValue::Host(property, member), shown == name));
            NativeValue::Undefined
        };
        if shown != name {
            hidden.push((key.clone(), value.clone()));
        }
        entries.push((key, value));
    }
    entries.append(&mut own);
    store.with_mut(|data| {
        data.entries = entries;
        data.hash_index = NativeHashIndex::default();
    });
    for (key, value) in hidden {
        native_define_ordinary_data_descriptor(object, &key, runtime::DataDescriptor {
            value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    for (key, accessor, enumerable) in accessors {
        native_define_ordinary_accessor(
            object.clone(),
            NativeValue::String(key),
            accessor.clone(),
            accessor,
            NativeValue::Boolean(enumerable),
            NativeValue::Boolean(true),
        );
    }
}

fn native_process_value() -> NativeValue {
    if let Some(object) = NATIVE_PROCESS.with(|slot| slot.borrow().clone()) {
        return NativeValue::Object(object);
    }
    let mut entries = Vec::new();
    for (name, value) in [
        ("version", NativeValue::String(runtime::process_version())),
        ("versions", native_process_versions()),
        ("arch", NativeValue::String(runtime::process_arch())),
        ("platform", NativeValue::String(runtime::process_platform())),
        ("stdout", native_process_stream_value(1)),
        ("stdin", native_process_stdin_value()),
        ("stderr", native_process_stream_value(2)),
        ("env", native_process_env_object()),
        ("argv", native_process_argv_value()),
        ("execArgv", NativeValue::Array(runtime::array_new(Vec::new()))),
        ("pid", NativeValue::Number(runtime::process_pid())),
        ("execPath", NativeValue::String(runtime::process_exec_path())),
    ] {
        entries.push((runtime::string(name), value));
    }
    let object = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    });
    NATIVE_PROCESS.with(|slot| *slot.borrow_mut() = Some(object.clone()));
    let value = NativeValue::Object(object);
    native_complete_host_object("process", &value, |name| {
        Some(match name {
            "domain" => NativeValue::Null,
            "_exiting" | "sourceMapsEnabled" => NativeValue::Boolean(false),
            "title" | "argv0" => NativeValue::String(runtime::string("node")),
            _ => return None,
        })
    });
    value
}

fn native_performance_value() -> NativeValue {
    if let Some(value) = NATIVE_PERFORMANCE.with(|slot| slot.borrow().clone()) {
        return value;
    }
    let value = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    }));
    NATIVE_PERFORMANCE.with(|slot| *slot.borrow_mut() = Some(value.clone()));
    let origin = runtime::date_now() - runtime::performance_now();
    native_complete_host_object("performance", &value, |name| {
        (name == "timeOrigin").then_some(NativeValue::Number(origin))
    });
    value
}

fn native_process_next_tick(callback: NativeValue, args: Vec<NativeValue>) {
    if !native_value_is_function(&callback) {
        runtime::throw_type_error_code(
            format!(
                "The \"callback\" argument must be of type function. Received {}",
                native_util_inherits_received(&callback)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    runtime::process_next_tick(Box::new(move || {
        native_value_call(callback, args, "process.nextTick");
    }));
}

/// `process.emitWarning(warning[, type[, code]][, ctor])` and its options form.
fn native_process_emit_warning(warning: NativeValue, kind: NativeValue, code: NativeValue, _ctor: NativeValue) {
    let invalid = |name: &str, expected: &str, value: &NativeValue| -> ! {
        runtime::throw_type_error_code(
            format!(
                "The \"{name}\" argument must be {expected}. Received {}",
                native_util_inherits_received(value)
            ),
            "ERR_INVALID_ARG_TYPE",
        )
    };
    let mut kind = kind;
    let mut code = code;
    let mut detail = None;
    if native_value_is_function(&kind) {
        kind = NativeValue::Undefined;
        code = NativeValue::Undefined;
    } else if !matches!(
        kind,
        NativeValue::Undefined | NativeValue::Null | NativeValue::String(_) | NativeValue::Number(_)
            | NativeValue::Boolean(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_)
    ) {
        let options = kind;
        code = native_value_get(options.clone(), runtime::string("code"));
        if let NativeValue::String(text) = native_value_get(options.clone(), runtime::string("detail")) {
            detail = Some(text);
        }
        kind = native_value_get(options, runtime::string("type"));
        if !native_value_test(&kind, "truthy") {
            kind = NativeValue::Undefined;
        }
    }
    let kind = match kind {
        NativeValue::Undefined => runtime::string("Warning"),
        NativeValue::String(text) => text,
        other => invalid("type", "of type string", &other),
    };
    let code = match code {
        NativeValue::Undefined => None,
        value if native_value_is_function(&value) => None,
        NativeValue::String(text) => Some(text),
        other => invalid("code", "of type string", &other),
    };
    let warning = if let NativeValue::String(message) = &warning {
        let error = native_caught(runtime::caught_value(runtime::error_new("Error", message.clone())));
        for (name, value) in [("name", Some(kind)), ("code", code), ("detail", detail)] {
            if let Some(value) = value {
                native_value_set(error.clone(), runtime::string(name), NativeValue::String(value));
            }
        }
        error
    } else if native_value_error_string(&warning).is_some() {
        warning
    } else {
        invalid("warning", "of type string or an instance of Error", &warning)
    };
    runtime::process_next_tick(Box::new(move || {
        let text = |name: &str| match native_value_get(warning.clone(), runtime::string(name)) {
            NativeValue::String(value) => Some(value),
            _ => None,
        };
        let name = text("name");
        runtime::process_warning_text(
            name.as_ref().is_some_and(|name| name == "DeprecationWarning"),
            &native_value_error_string(&warning).unwrap_or_else(|| runtime::string("")),
            text("code").filter(|code| !code.is_empty()).as_ref(),
            text("detail").as_ref(),
        );
        native_emitter_invoke_impl(
            &native_process_value(),
            "emit",
            &[NativeValue::String(runtime::string("warning")), warning.clone()],
            false,
        );
    }));
}
