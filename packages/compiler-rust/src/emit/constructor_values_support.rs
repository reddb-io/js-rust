// Stable references for standard constructors used by reflection. Direct
// construction still uses the typed frontend. No arbitrary source is run.
const NATIVE_CTOR_NAMES: &[&str] = &[
    "ArrayBuffer",
    "DataView",
    "Float32Array",
    "Float64Array",
    "Int8Array",
    "Int16Array",
    "Int32Array",
    "Uint8ClampedArray",
    "Uint16Array",
    "Uint32Array",
    "BigInt64Array",
    "BigUint64Array",
    "WeakMap",
    "WeakSet",
    "WeakRef",
    "FinalizationRegistry",
    "Proxy",
];
thread_local! {
    static NATIVE_CTOR_PROTOTYPES: std::cell::RefCell<Vec<(u8,NativeValue)>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn native_builtin_prototype(kind: u8) -> NativeValue {
    if let Some((_, value)) =
        NATIVE_CTOR_PROTOTYPES.with(|cell| cell.borrow().iter().find(|(k, _)| *k == kind).cloned())
    {
        return value;
    }
    let value = if (42..=51).contains(&kind) {
        native_typed_array_kind_prototype(NATIVE_CTOR_NAMES[(kind - 40) as usize])
    } else {
        native_ordinary_object_construct(Vec::new())
    };
    let define = |key: &str, function| {
        native_define_ordinary_data_descriptor(
            &value,
            &runtime::string(key),
            runtime::DataDescriptor {
                value: Some(NativeValue::WebConstructor(function)),
                writable: Some(true),
                enumerable: Some(false),
                configurable: Some(true),
            },
        );
    };
    if matches!(kind, 107 | 108) {
        let ctor = if kind == 107 { NativeValue::HttpIncomingMessageConstructor } else { NativeValue::HttpServerResponseConstructor };
        native_define_ordinary_data_descriptor(&value, &runtime::string("constructor"), runtime::DataDescriptor {
            value: Some(ctor), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    } else if kind == 78 {
        for (index, name) in NATIVE_DATE_METHODS.iter().enumerate() {
            native_define_ordinary_data_descriptor(&value, &runtime::string(name), runtime::DataDescriptor {
                value: Some(NativeValue::DateMethod(index as u8)),
                writable: Some(true), enumerable: Some(false), configurable: Some(true),
            });
        }
        native_define_ordinary_data_descriptor(&value, &runtime::string("constructor"), runtime::DataDescriptor {
            value: Some(NativeValue::DateConstructor),
            writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    } else if matches!(kind, 59 | 68) {
        let end = if kind == 59 { 68 } else { 76 };
        native_define_ordinary_getter(
            value.clone(), NativeValue::String(runtime::string("size")),
            NativeValue::WebConstructor(if kind == 59 { 76 } else { 77 }),
            NativeValue::Boolean(false), NativeValue::Boolean(true),
        );
        native_define_ordinary_data_descriptor(&value, &runtime::string("constructor"), runtime::DataDescriptor {
            value: Some(if kind == 59 { NativeValue::MapConstructor } else { NativeValue::SetConstructor }),
            writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
        for op in kind..end {
            define(COLLECTION_METHODS[(op - 59) as usize], op);
        }
    } else {
        define("constructor", kind);
    }
    match kind {
        12 => define("toString", 19),
        28 => define("valueOf", 29),
        52 => {
            define("has", 20);
            define("get", 21);
            define("set", 22);
            define("delete", 23);
        }
        53 => {
            define("has", 24);
            define("add", 25);
            define("delete", 26);
        }
        54 => define("deref", 27),
        _ => {}
    }
    NATIVE_CTOR_PROTOTYPES.with(|cell| cell.borrow_mut().push((kind, value.clone())));
    value
}
fn native_builtin_static(kind: u8, key: &runtime::JsString) -> NativeValue {
    let name = NATIVE_CTOR_NAMES[(kind - 40) as usize];
    match key.well_formed_utf8() {
        Some("isView") if kind == 40 => NativeValue::WebConstructor(109),
        Some("name") => NativeValue::String(runtime::string(name)),
        Some("prototype") if kind != 56 => native_builtin_prototype(kind),
        Some("length") => NativeValue::Number(match kind {
            52 | 53 => 0.,
            56 => 2.,
            _ => 1.,
        }),
        Some("BYTES_PER_ELEMENT") if (42..=51).contains(&kind) => NativeValue::Number(match kind {
            44 | 47 => 1.,
            45 | 48 => 2.,
            42 | 46 | 49 => 4.,
            _ => 8.,
        }),
        _ => NativeValue::Undefined,
    }
}
fn native_uint8_from(args: Vec<NativeValue>) -> NativeValue {
    let source = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let map = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    if !matches!(map, NativeValue::Undefined) && !native_value_is_function(&map) {
        runtime::throw_type_error("Uint8Array.from mapping function is not callable".into());
    }
    let this_arg = args.get(2).cloned().unwrap_or(NativeValue::Undefined);
    let items = if let NativeValue::String(text) = &source {
        runtime::string_code_point_strings(text)
            .into_iter()
            .map(NativeValue::String)
            .collect()
    } else {
        native_value_apply_arguments(&source)
    };
    let bytes = runtime::bytes_alloc::<u8>(items.len() as f64);
    for (i, item) in items.into_iter().enumerate() {
        let next = if matches!(map, NativeValue::Undefined) {
            item
        } else {
            native_value_call_with_this(
                map.clone(),
                this_arg.clone(),
                vec![item, NativeValue::Number(i as f64)],
                "mapFn",
            )
        };
        runtime::bytes_set(&bytes, i as f64, native_compare_number(&next));
    }
    native_box_web_bytes(bytes)
}
