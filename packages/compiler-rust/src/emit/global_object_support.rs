// The global object holds the standard built-ins as own properties, with the
// same values the bare identifiers produce, so `global.Array === Array` and a
// context captured from `globalThis` sees them. Attributes follow Node: writable
// and configurable, and enumerable only for the host functions.
fn native_global_object() -> NativeValue {
    if let Some(global) = NATIVE_GLOBAL_OBJECT.with(|slot| slot.borrow().clone()) {
        return NativeValue::Object(global);
    }
    let global = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    });
    // Publish first: a built-in value may consult the global object itself.
    NATIVE_GLOBAL_OBJECT.with(|slot| *slot.borrow_mut() = Some(global.clone()));
    let value = NativeValue::Object(global);
    native_install_globals(&value);
    value
}

/// The global `crypto` (Web Crypto) as a value. Its `subtle` carries no
/// methods on the erased path, so feature detection selects a fallback.
fn native_webcrypto_value() -> NativeValue {
    let value = NATIVE_WEBCRYPTO.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let empty = || {
                    runtime::Gc::new(NativeMap {
                        null_prototype: false,
                        symbol_properties: None,
                        entries: Vec::new(),
                        hash_index: NativeHashIndex::default(),
                    })
                };
                let store = empty();
                let owner = NativeValue::Object(store.clone());
                for name in ["getRandomValues", "randomUUID"] {
                    let key = runtime::string(name);
                    if let Some(function) = native_standard_function(NATIVE_STANDARD_CRYPTO, &key) {
                        native_value_set(owner.clone(), key, function);
                    }
                }
                native_value_set(owner, runtime::string("subtle"), NativeValue::Object(empty()));
                store
            })
            .clone()
    });
    NativeValue::Object(value)
}

fn native_install_global(global: &NativeValue, name: &str, value: NativeValue, enumerable: bool) {
    native_define_ordinary_data_descriptor(
        global,
        &runtime::string(name),
        runtime::DataDescriptor {
            value: Some(value),
            writable: Some(true),
            enumerable: Some(enumerable),
            configurable: Some(true),
        },
    );
}

fn native_install_globals(global: &NativeValue) {
    let enumerable = [
        ("global", global.clone()),
        ("clearImmediate", NativeValue::WebConstructor(117)),
        ("setImmediate", NativeValue::WebConstructor(111)),
        ("clearInterval", NativeValue::WebConstructor(116)),
        ("clearTimeout", NativeValue::WebConstructor(115)),
        ("setInterval", NativeValue::WebConstructor(114)),
        ("setTimeout", NativeValue::WebConstructor(113)),
        ("queueMicrotask", NativeValue::WebConstructor(112)),
        ("structuredClone", NativeValue::Host("globalThis", "structuredClone")),
    ];
    for (name, value) in enumerable {
        native_install_global(global, name, value, true);
    }
    for name in ["atob", "btoa"] {
        let key = runtime::string(name);
        if let Some(function) = native_standard_function(NATIVE_STANDARD_GLOBAL, &key) {
            native_install_global(global, name, function, true);
        }
    }
    let enumerable = [
        ("performance", native_performance_value()),
        ("fetch", NativeValue::Fetch),
        ("crypto", native_webcrypto_value()),
        ("navigator", native_navigator_value()),
    ];
    for (name, value) in enumerable {
        native_install_global(global, name, value, true);
    }
    let hidden = [
        ("globalThis", global.clone()),
        ("process", native_process_value()),
        ("WeakRef", NativeValue::WebConstructor(54)),
        ("FinalizationRegistry", NativeValue::WebConstructor(55)),
        ("AbortController", NativeValue::Host("globalThis", "AbortController")),
        ("Iterator", NativeValue::Host("globalThis", "Iterator")),
        ("AbortSignal", NativeValue::AbortSignalConstructor),
        ("RegExp", NativeValue::RegexConstructor),
        ("unescape", NativeValue::LegacyUnescape),
        ("String", NativeValue::WebConstructor(118)),
        (
            "Number",
            NativeValue::WebConstructor(NATIVE_NUMBER_CONSTRUCTOR),
        ),
        (
            "Boolean",
            NativeValue::WebConstructor(NATIVE_BOOLEAN_CONSTRUCTOR),
        ),
        (
            "Function",
            NativeValue::WebConstructor(NATIVE_FUNCTION_CONSTRUCTOR),
        ),
        ("Object", NativeValue::ObjectConstructor),
        ("Array", NativeValue::WebConstructor(10)),
        ("Symbol", NativeValue::WebConstructor(12)),
        ("Math", native_math_value()),
        ("JSON", native_json_value()),
        ("Reflect", native_reflect_value()),
        ("Map", NativeValue::MapConstructor),
        ("Set", NativeValue::SetConstructor),
        ("Date", NativeValue::DateConstructor),
        ("Promise", NativeValue::PromiseConstructor),
        ("WeakMap", NativeValue::WebConstructor(52)),
        ("WeakSet", NativeValue::WebConstructor(53)),
        ("Proxy", NativeValue::WebConstructor(56)),
        ("BigInt", NativeValue::WebConstructor(28)),
        ("eval", NativeValue::WebConstructor(30)),
        ("ArrayBuffer", NativeValue::WebConstructor(40)),
        ("DataView", NativeValue::WebConstructor(41)),
        ("Uint8Array", NativeValue::WebConstructor(9)),
        ("Float16Array", NativeValue::WebConstructor(110)),
        ("Float32Array", NativeValue::WebConstructor(42)),
        ("Float64Array", NativeValue::WebConstructor(43)),
        ("Int8Array", NativeValue::WebConstructor(44)),
        ("Int16Array", NativeValue::WebConstructor(45)),
        ("Int32Array", NativeValue::WebConstructor(46)),
        ("Uint8ClampedArray", NativeValue::WebConstructor(47)),
        ("Uint16Array", NativeValue::WebConstructor(48)),
        ("Uint32Array", NativeValue::WebConstructor(49)),
        ("BigInt64Array", NativeValue::WebConstructor(50)),
        ("BigUint64Array", NativeValue::WebConstructor(51)),
        ("ReadableStream", NativeValue::WebConstructor(0)),
        ("TransformStream", NativeValue::WebConstructor(119)),
        ("Blob", NativeValue::WebConstructor(1)),
        ("URLSearchParams", NativeValue::WebConstructor(2)),
        ("File", NativeValue::WebConstructor(3)),
        ("URL", NativeValue::WebConstructor(4)),
        ("MessagePort", NativeValue::WebConstructor(5)),
        ("Response", NativeValue::WebConstructor(6)),
        ("Headers", NativeValue::WebConstructor(7)),
        ("FormData", NativeValue::WebConstructor(8)),
        ("Request", NativeValue::WebConstructor(11)),
    ];
    for (name, value) in hidden {
        native_install_global(global, name, value, false);
    }
    for name in [
        "parseInt",
        "parseFloat",
        "isNaN",
        "isFinite",
        "encodeURIComponent",
        "decodeURIComponent",
        "encodeURI",
        "decodeURI",
    ] {
        let key = runtime::string(name);
        if let Some(function) = native_standard_function(NATIVE_STANDARD_GLOBAL, &key) {
            native_install_global(global, name, function, false);
        }
    }
    for (name, value) in [
        ("undefined", NativeValue::Undefined),
        ("NaN", NativeValue::Number(f64::NAN)),
        ("Infinity", NativeValue::Number(f64::INFINITY)),
    ] {
        native_define_ordinary_data_descriptor(
            global,
            &runtime::string(name),
            runtime::DataDescriptor {
                value: Some(value),
                writable: Some(false),
                enumerable: Some(false),
                configurable: Some(false),
            },
        );
    }
    native_install_buffer_global(global);
    native_install_class_globals(global);
}
