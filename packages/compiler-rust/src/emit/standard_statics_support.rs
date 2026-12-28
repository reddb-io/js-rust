// Built-in static functions read as values, such as `const keys = Object.keys`
// or `context.Object.keys`. Each one is a single function value with Node's name
// and length; calling it reuses the operation a direct call performs.
const NATIVE_STANDARD_OBJECT: u8 = 0;
const NATIVE_STANDARD_ARRAY: u8 = 1;
const NATIVE_STANDARD_DATE: u8 = 2;
const NATIVE_STANDARD_NUMBER: u8 = 3;
const NATIVE_STANDARD_STRING: u8 = 4;
const NATIVE_STANDARD_GLOBAL: u8 = 5;
const NATIVE_STANDARD_CRYPTO: u8 = 6;
const NATIVE_STANDARD_REFLECT: u8 = 7;
// `WebConstructor` kinds: table functions from 120, then constructor values.
const NATIVE_STANDARD_FIRST: u8 = 120;
const NATIVE_FUNCTION_CONSTRUCTOR: u8 = 200;
const NATIVE_NUMBER_CONSTRUCTOR: u8 = 201;
const NATIVE_BOOLEAN_CONSTRUCTOR: u8 = 202;
const NATIVE_FUNCTION_PROTOTYPE: u8 = 203;
const NATIVE_UNPORTED_VERSION: u8 = 204;

const NATIVE_STANDARD_FUNCTIONS: &[(u8, &str, u8)] = &[
    (NATIVE_STANDARD_OBJECT, "keys", 1),
    (NATIVE_STANDARD_OBJECT, "values", 1),
    (NATIVE_STANDARD_OBJECT, "entries", 1),
    (NATIVE_STANDARD_OBJECT, "assign", 2),
    (NATIVE_STANDARD_OBJECT, "create", 2),
    (NATIVE_STANDARD_OBJECT, "defineProperty", 3),
    (NATIVE_STANDARD_OBJECT, "defineProperties", 2),
    (NATIVE_STANDARD_OBJECT, "getOwnPropertyDescriptor", 2),
    (NATIVE_STANDARD_OBJECT, "getOwnPropertyDescriptors", 1),
    (NATIVE_STANDARD_OBJECT, "getOwnPropertyNames", 1),
    (NATIVE_STANDARD_OBJECT, "getOwnPropertySymbols", 1),
    (NATIVE_STANDARD_OBJECT, "setPrototypeOf", 2),
    (NATIVE_STANDARD_OBJECT, "freeze", 1),
    (NATIVE_STANDARD_OBJECT, "isFrozen", 1),
    (NATIVE_STANDARD_OBJECT, "is", 2),
    (NATIVE_STANDARD_OBJECT, "hasOwn", 2),
    (NATIVE_STANDARD_OBJECT, "fromEntries", 1),
    (NATIVE_STANDARD_ARRAY, "from", 1),
    (NATIVE_STANDARD_ARRAY, "of", 0),
    (NATIVE_STANDARD_DATE, "now", 0),
    (NATIVE_STANDARD_DATE, "parse", 1),
    (NATIVE_STANDARD_DATE, "UTC", 7),
    (NATIVE_STANDARD_NUMBER, "isInteger", 1),
    (NATIVE_STANDARD_NUMBER, "isSafeInteger", 1),
    (NATIVE_STANDARD_NUMBER, "isFinite", 1),
    (NATIVE_STANDARD_NUMBER, "isNaN", 1),
    (NATIVE_STANDARD_STRING, "fromCharCode", 1),
    (NATIVE_STANDARD_STRING, "fromCodePoint", 1),
    (NATIVE_STANDARD_GLOBAL, "parseInt", 2),
    (NATIVE_STANDARD_GLOBAL, "parseFloat", 1),
    (NATIVE_STANDARD_GLOBAL, "isNaN", 1),
    (NATIVE_STANDARD_GLOBAL, "isFinite", 1),
    (NATIVE_STANDARD_GLOBAL, "encodeURIComponent", 1),
    (NATIVE_STANDARD_GLOBAL, "decodeURIComponent", 1),
    (NATIVE_STANDARD_GLOBAL, "encodeURI", 1),
    (NATIVE_STANDARD_GLOBAL, "decodeURI", 1),
    (NATIVE_STANDARD_GLOBAL, "atob", 1),
    (NATIVE_STANDARD_GLOBAL, "btoa", 1),
    (NATIVE_STANDARD_CRYPTO, "getRandomValues", 1),
    (NATIVE_STANDARD_CRYPTO, "randomUUID", 0),
    (NATIVE_STANDARD_REFLECT, "defineProperty", 3),
    (NATIVE_STANDARD_REFLECT, "deleteProperty", 2),
    (NATIVE_STANDARD_REFLECT, "construct", 2),
    (NATIVE_STANDARD_REFLECT, "get", 2),
    (NATIVE_STANDARD_REFLECT, "getOwnPropertyDescriptor", 2),
    (NATIVE_STANDARD_REFLECT, "has", 2),
    (NATIVE_STANDARD_REFLECT, "isExtensible", 1),
    (NATIVE_STANDARD_REFLECT, "ownKeys", 1),
    (NATIVE_STANDARD_REFLECT, "preventExtensions", 1),
    (NATIVE_STANDARD_REFLECT, "set", 3),
    (NATIVE_STANDARD_REFLECT, "setPrototypeOf", 2),
];

thread_local! {
    static NATIVE_REFLECT: std::cell::RefCell<Option<NativeValue>> =
        const { std::cell::RefCell::new(None) };
}

/// The `Reflect` namespace object. Its functions have their own identities,
/// apart from the `Object` functions with the same names.
fn native_reflect_value() -> NativeValue {
    NATIVE_REFLECT.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let object = native_ordinary_object_construct(vec![]);
                let define = |name: &str, value: NativeValue| {
                    native_define_ordinary_data_descriptor(
                        &object,
                        &runtime::string(name),
                        runtime::DataDescriptor {
                            value: Some(value),
                            writable: Some(true),
                            enumerable: Some(false),
                            configurable: Some(true),
                        },
                    );
                };
                for (index, (owner, name, _)) in NATIVE_STANDARD_FUNCTIONS.iter().enumerate() {
                    if *owner == NATIVE_STANDARD_REFLECT {
                        let op = NATIVE_STANDARD_FIRST + index as u8;
                        define(name, NativeValue::WebConstructor(op));
                    }
                }
                define("apply", NativeValue::WebConstructor(57));
                define("getPrototypeOf", NativeValue::WebConstructor(15));
                object
            })
            .clone()
    })
}

/// `Reflect.defineProperty` reports a rejected definition as `false`. Errors
/// from the descriptor or a trap still propagate.
fn native_reflect_define_property(
    target: NativeValue,
    key: NativeValue,
    descriptor: NativeValue,
) -> bool {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        native_define_ordinary_property(target, key, descriptor)
    }));
    let Err(payload) = result else {
        return true;
    };
    let caught = runtime::caught_from_panic(payload);
    let rejected = runtime::caught_is_error(&caught) && {
        let message = runtime::error_message(&runtime::caught_error_value(&caught));
        ["Cannot redefine property: ", "Cannot define property "]
            .iter()
            .any(|prefix| message.to_utf8_lossy().starts_with(prefix))
    };
    if !rejected {
        runtime::rethrow_caught(caught);
    }
    false
}

fn native_standard_function(owner: u8, key: &runtime::JsString) -> Option<NativeValue> {
    let name = key.well_formed_utf8()?;
    // `Object.getPrototypeOf` already has a value shared with `Reflect`.
    if owner == NATIVE_STANDARD_OBJECT && name == "getPrototypeOf" {
        return Some(NativeValue::WebConstructor(16));
    }
    NATIVE_STANDARD_FUNCTIONS
        .iter()
        .position(|(candidate, member, _)| *candidate == owner && *member == name)
        .map(|index| NativeValue::WebConstructor(NATIVE_STANDARD_FIRST + index as u8))
}

fn native_standard_entry(op: u8) -> (u8, &'static str, u8) {
    NATIVE_STANDARD_FUNCTIONS[(op - NATIVE_STANDARD_FIRST) as usize]
}

/// Property reads on a built-in constructor value, and `name`/`length` of the
/// functions this table defines.
fn native_standard_property(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    let name = key.well_formed_utf8()?;
    let owner = match value {
        NativeValue::ObjectConstructor => NATIVE_STANDARD_OBJECT,
        NativeValue::DateConstructor => NATIVE_STANDARD_DATE,
        NativeValue::ArrayJoinMethod | NativeValue::ArraySpliceMethod => {
            return match name {
                "call" => Some(NativeValue::FunctionCall),
                "apply" => Some(NativeValue::WebConstructor(39)),
                _ => None,
            };
        }
        NativeValue::WebConstructor(kind) => {
            // Every built-in function value supports `call` and `apply`.
            match name {
                "call" => return Some(NativeValue::FunctionCall),
                "apply" => return Some(NativeValue::WebConstructor(39)),
                _ => {}
            }
            match *kind {
                10 => NATIVE_STANDARD_ARRAY,
                NATIVE_NUMBER_CONSTRUCTOR => {
                    if let Some(constant) = native_number_constant(name) {
                        return Some(NativeValue::Number(constant));
                    }
                    return match name {
                        "name" => Some(NativeValue::String(runtime::string("Number"))),
                        "length" => Some(NativeValue::Number(1.0)),
                        "prototype" => Some(native_primitive_prototype(false)),
                        "parseInt" | "parseFloat" => {
                            native_standard_function(NATIVE_STANDARD_GLOBAL, key)
                        }
                        _ => native_standard_function(NATIVE_STANDARD_NUMBER, key),
                    };
                }
                NATIVE_BOOLEAN_CONSTRUCTOR => {
                    return match name {
                        "name" => Some(NativeValue::String(runtime::string("Boolean"))),
                        "length" => Some(NativeValue::Number(1.0)),
                        "prototype" => Some(native_builtin_prototype(*kind)),
                        _ => None,
                    };
                }
                NATIVE_FUNCTION_CONSTRUCTOR => {
                    return match name {
                        "name" => Some(NativeValue::String(runtime::string("Function"))),
                        "length" => Some(NativeValue::Number(1.0)),
                        "prototype" => Some(NativeValue::WebConstructor(NATIVE_FUNCTION_PROTOTYPE)),
                        _ => None,
                    };
                }
                NATIVE_FUNCTION_PROTOTYPE => {
                    return match name {
                        "name" => Some(NativeValue::String(runtime::string(""))),
                        "length" => Some(NativeValue::Number(0.0)),
                        "toString" => Some(NativeValue::WebConstructor(37)),
                        "bind" => Some(NativeValue::WebConstructor(38)),
                        "constructor" => {
                            Some(NativeValue::WebConstructor(NATIVE_FUNCTION_CONSTRUCTOR))
                        }
                        "prototype" => Some(NativeValue::Undefined),
                        _ => None,
                    };
                }
                // `Reflect.apply` and the `getPrototypeOf` functions.
                kind @ (15 | 16 | 57) => {
                    return match name {
                        "name" => Some(NativeValue::String(runtime::string(if kind == 57 {
                            "apply"
                        } else {
                            "getPrototypeOf"
                        }))),
                        "length" => Some(NativeValue::Number(if kind == 57 { 3.0 } else { 1.0 })),
                        _ => None,
                    };
                }
                80..=106 => {
                    return (name == "name").then(|| {
                        NativeValue::String(runtime::string(
                            NATIVE_MATH_NAMES[usize::from(*kind - 80)],
                        ))
                    });
                }
                op @ NATIVE_STANDARD_FIRST..NATIVE_FUNCTION_CONSTRUCTOR => {
                    let (_, function, length) = native_standard_entry(op);
                    return match name {
                        "name" => Some(NativeValue::String(runtime::string(function))),
                        "length" => Some(NativeValue::Number(f64::from(length))),
                        "prototype" => Some(NativeValue::Undefined),
                        _ => None,
                    };
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    native_standard_function(owner, key)
}

fn native_number_constant(name: &str) -> Option<f64> {
    Some(match name {
        "MAX_SAFE_INTEGER" => 9007199254740991.0,
        "MIN_SAFE_INTEGER" => -9007199254740991.0,
        "MAX_VALUE" => f64::MAX,
        "MIN_VALUE" => f64::from_bits(1),
        "EPSILON" => f64::EPSILON,
        "POSITIVE_INFINITY" => f64::INFINITY,
        "NEGATIVE_INFINITY" => f64::NEG_INFINITY,
        "NaN" => f64::NAN,
        _ => return None,
    })
}

/// The name `Function.prototype.toString` prints for a built-in function value.
fn native_builtin_function_name(value: &NativeValue) -> Option<&'static str> {
    Some(match value {
        NativeValue::ObjectConstructor => "Object",
        NativeValue::MapConstructor => "Map",
        NativeValue::SetConstructor => "Set",
        NativeValue::DateConstructor => "Date",
        NativeValue::PromiseConstructor => "Promise",
        NativeValue::RegexConstructor => "RegExp",
        NativeValue::ObjectHasOwnProperty => "hasOwnProperty",
        NativeValue::ObjectToString | NativeValue::ErrorPrototypeToString => "toString",
        NativeValue::ObjectIsPrototypeOf => "isPrototypeOf",
        NativeValue::ArraySpliceMethod => "splice",
        NativeValue::ArrayJoinMethod => "join",
        NativeValue::ArrayMapMethod => "map",
        NativeValue::ArrayIndexOfMethod => "indexOf",
        NativeValue::FunctionCall => "call",
        NativeValue::BindIntrinsic => "bind",
        NativeValue::WebConstructor(kind) => match *kind {
            0 => "ReadableStream",
            1 => "Blob",
            2 => "URLSearchParams",
            3 => "File",
            4 => "URL",
            5 => "MessagePort",
            6 => "Response",
            7 => "Headers",
            8 => "FormData",
            9 => "Uint8Array",
            10 => "Array",
            11 => "Request",
            12 => "Symbol",
            15 | 16 => "getPrototypeOf",
            28 => "BigInt",
            37 => "toString",
            38 => "bind",
            39 => "apply",
            40..=56 | 110 => native_reflected_constructor_name(*kind),
            57 => "apply",
            58 => "isArray",
            80..=106 => NATIVE_MATH_NAMES[usize::from(*kind - 80)],
            111..=117 => NATIVE_SCHEDULERS[usize::from(*kind - 111)],
            118 => "String",
            op @ NATIVE_STANDARD_FIRST..NATIVE_FUNCTION_CONSTRUCTOR => native_standard_entry(op).1,
            NATIVE_FUNCTION_CONSTRUCTOR => "Function",
            NATIVE_NUMBER_CONSTRUCTOR => "Number",
            NATIVE_BOOLEAN_CONSTRUCTOR => "Boolean",
            NATIVE_FUNCTION_PROTOTYPE => "",
            _ => return None,
        },
        _ => return None,
    })
}

fn native_own_property_names(value: &NativeValue) -> Vec<runtime::JsString> {
    let mut keys = native_value_own_keys(value);
    native_instance_error_names(value, &mut keys);
    if native_value_is_array(value) && !keys.iter().any(|key| key == "length") {
        keys.push(runtime::string("length"));
    }
    keys.sort_by_key(|key| {
        key.parse::<u32>()
            .ok()
            .filter(|index| *index != u32::MAX && *key == index.to_string())
            .map(|index| (0, index))
            .unwrap_or((1, 0))
    });
    keys
}

/// `Object.values` and `Object.entries` read each enumerable own property once,
/// in `Object.keys` order.
fn native_object_enumerable_entries(value: NativeValue) -> Vec<(NativeValue, NativeValue)> {
    let keys = native_array_from_dynamic(native_value_keys(value.clone()));
    (0..runtime::array_len(&keys) as usize)
        .map(|index| {
            let key = runtime::array_get(&keys, index as f64);
            let name = native_value_string(key.clone());
            (key, native_value_get(value.clone(), name))
        })
        .collect()
}

fn native_standard_array(values: Vec<NativeValue>) -> NativeValue {
    NativeValue::Array(runtime::array_new(values))
}

fn native_map_from_entries(source: NativeValue) -> NativeValue {
    let map = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    });
    if !matches!(source, NativeValue::Undefined | NativeValue::Null) {
        let entries = native_array_from_dynamic(source);
        for index in 0..runtime::array_len(&entries) as usize {
            let entry = runtime::array_get(&entries, index as f64);
            if !native_value_test(&entry, "objectInstance") {
                runtime::throw_type_error(format!(
                    "Iterator value {} is not an entry object",
                    native_value_string(entry)
                ));
            }
            let key = native_map_key(native_value_get(entry.clone(), runtime::string("0")));
            let value = native_value_get(entry, runtime::string("1"));
            let hash = native_value_key_hash(&key);
            js_map_set(&map, key, value, hash, native_value_same_key);
        }
    }
    NativeValue::Map(map)
}

/// `super(entries)` of a class that extends Map: every entry goes through the
/// `set` method of the instance.
fn native_map_subclass_seed(instance: NativeValue, source: NativeValue) -> NativeValue {
    if !matches!(source, NativeValue::Undefined | NativeValue::Null) {
        let adder = match native_map_subclass_storage(&instance, "set") {
            Some(map) => NativeValue::Map(map),
            None => native_value_get(instance.clone(), runtime::string("set")),
        };
        let entries = native_array_from_dynamic(source);
        for index in 0..runtime::array_len(&entries) as usize {
            let entry = runtime::array_get(&entries, index as f64);
            if !native_value_test(&entry, "objectInstance") {
                runtime::throw_type_error(format!(
                    "Iterator value {} is not an entry object",
                    native_value_string(entry)
                ));
            }
            let key = native_value_get(entry.clone(), runtime::string("0"));
            let value = native_value_get(entry, runtime::string("1"));
            if let NativeValue::Map(map) = &adder {
                let key = native_map_key(key);
                let hash = native_value_key_hash(&key);
                js_map_set(map, key, value, hash, native_value_same_key);
            } else {
                native_value_call_with_this(adder.clone(), instance.clone(), vec![key, value], "set");
            }
        }
    }
    NativeValue::Undefined
}

/// `new value(...)` where `value` is a standard constructor reached through a
/// property or alias (`new (context.Map)(entries)`).
fn native_standard_construct(
    constructor: &NativeValue,
    args: &[NativeValue],
) -> Option<NativeValue> {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    Some(match constructor {
        NativeValue::MapConstructor => native_map_from_entries(argument(0)),
        NativeValue::WebConstructor(10) => {
            native_array_apply_construct(native_standard_array(args.to_vec()))
        }
        NativeValue::WebConstructor(40) => {
            let length = native_compare_number(&argument(0));
            let length = if length.is_nan() { 0.0 } else { length };
            NativeValue::ArrayBuffer(runtime::bytes_alloc::<u8>(length))
        }
        NativeValue::WebConstructor(41) => native_new_data_view(args),
        NativeValue::WebConstructor(kind @ (42..=51 | 110)) => native_typed_construct(*kind, args),
        NativeValue::WebConstructor(1) => native_blob_new(argument(0), argument(1)),
        NativeValue::WebConstructor(2) => native_search_params_from(argument(0)),
        NativeValue::WebConstructor(4) => {
            let input = native_value_string(argument(0));
            NativeValue::Url(match argument(1) {
                NativeValue::Undefined => runtime::url_new(&input),
                base => runtime::url_new_base(&input, &native_value_string(base)),
            })
        }
        NativeValue::WebConstructor(6) => native_response_new(argument(0), argument(1)),
        NativeValue::WebConstructor(7) => native_headers_new(argument(0)),
        NativeValue::WebConstructor(8) if args.is_empty() => {
            NativeValue::FormData(runtime::array_new(Vec::new()))
        }
        NativeValue::WebConstructor(11) if !args.is_empty() => {
            native_request_new(argument(0), argument(1))
        }
        NativeValue::WebConstructor(54) => native_weak_ref_new(argument(0)),
        NativeValue::WebConstructor(55) => native_finalization_registry_new(argument(0)),
        _ => return None,
    })
}

fn native_standard_call(op: u8, args: Vec<NativeValue>) -> NativeValue {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    match op {
        NATIVE_NUMBER_CONSTRUCTOR => {
            return NativeValue::Number(match args.first() {
                None => 0.0,
                Some(value) => native_compare_number(value),
            });
        }
        NATIVE_BOOLEAN_CONSTRUCTOR => {
            return NativeValue::Boolean(native_value_test(&argument(0), "truthy"));
        }
        NATIVE_FUNCTION_PROTOTYPE => return NativeValue::Undefined,
        NATIVE_UNPORTED_VERSION => runtime::throw_error_code(
            "js-rust: process.versions other than process.versions.node is not ported".into(),
            "JSR1031",
        ),
        NATIVE_FUNCTION_CONSTRUCTOR => runtime::throw_error_code(
            "js-rust JSR1031: Function from source text requires evaluation".into(),
            "JSR1031",
        ),
        _ => {}
    }
    let (owner, name, _) = native_standard_entry(op);
    if owner == NATIVE_STANDARD_REFLECT
        && name != "construct"
        && !native_value_test(&argument(0), "objectInstance")
    {
        runtime::throw_type_error(format!("Reflect.{name} called on non-object"));
    }
    match (owner, name) {
        (NATIVE_STANDARD_REFLECT, "defineProperty") => NativeValue::Boolean(
            native_reflect_define_property(argument(0), argument(1), argument(2)),
        ),
        (NATIVE_STANDARD_REFLECT, "deleteProperty") => {
            NativeValue::Boolean(native_delete_computed(argument(0), argument(1), false))
        }
        (NATIVE_STANDARD_REFLECT, "construct") => {
            let target = argument(0);
            if !native_value_is_constructor(&target) {
                runtime::throw_type_error(format!(
                    "{} is not a constructor",
                    native_value_string(target)
                ));
            }
            if args.get(2).is_some_and(|new_target| !native_value_eq(new_target, &target)) {
                runtime::throw_error_code(
                    "js-rust JSR1031: Reflect.construct with another new.target is not ported"
                        .into(),
                    "JSR1031",
                );
            }
            if matches!(argument(1), NativeValue::Null | NativeValue::Undefined) {
                runtime::throw_type_error("CreateListFromArrayLike called on non-object".into());
            }
            native_construct_callable(target, native_value_apply_arguments(&argument(1)))
        }
        (NATIVE_STANDARD_REFLECT, "get") => {
            let receiver = args.get(2).cloned().unwrap_or_else(|| argument(0));
            native_reflect_get(argument(0), argument(1), receiver)
        }
        (NATIVE_STANDARD_REFLECT, "set") => {
            let receiver = args.get(3).cloned().unwrap_or_else(|| argument(0));
            NativeValue::Boolean(native_reflect_set(
                argument(0),
                argument(1),
                argument(2),
                receiver,
            ))
        }
        (NATIVE_STANDARD_REFLECT, "has") => {
            NativeValue::Boolean(native_reflect_has(argument(0), argument(1)))
        }
        (NATIVE_STANDARD_REFLECT, "ownKeys") => {
            NativeValue::Array(native_reflect_own_keys(argument(0)))
        }
        (NATIVE_STANDARD_REFLECT, "getOwnPropertyDescriptor") => {
            native_own_property_descriptor(argument(0), argument(1))
        }
        (NATIVE_STANDARD_REFLECT, "setPrototypeOf") => {
            native_set_object_prototype(argument(0), argument(1));
            NativeValue::Boolean(true)
        }
        // Only freezing makes a represented object non-extensible.
        (NATIVE_STANDARD_REFLECT, "isExtensible") => {
            NativeValue::Boolean(!native_object_frozen(&argument(0)))
        }
        (NATIVE_STANDARD_REFLECT, "preventExtensions") => runtime::throw_error_code(
            "js-rust JSR1031: Reflect.preventExtensions is not ported".into(),
            "JSR1031",
        ),
        (NATIVE_STANDARD_OBJECT, "keys") => native_value_keys(argument(0)),
        (NATIVE_STANDARD_OBJECT, "values") => native_standard_array(
            native_object_enumerable_entries(argument(0))
                .into_iter()
                .map(|(_, value)| value)
                .collect(),
        ),
        (NATIVE_STANDARD_OBJECT, "entries") => native_standard_array(
            native_object_enumerable_entries(argument(0))
                .into_iter()
                .map(|(key, value)| native_standard_array(vec![key, value]))
                .collect(),
        ),
        (NATIVE_STANDARD_OBJECT, "assign") => {
            native_object_assign_args(native_standard_array(args.clone()))
        }
        (NATIVE_STANDARD_OBJECT, "create") => {
            let object = match argument(0) {
                NativeValue::Null => NativeValue::Object(runtime::Gc::new(NativeMap {
                    null_prototype: true,
                    symbol_properties: None,
                    entries: Vec::new(),
                    hash_index: NativeHashIndex::default(),
                })),
                prototype => native_set_object_prototype(
                    native_ordinary_object_construct(Vec::new()),
                    prototype,
                ),
            };
            match argument(1) {
                NativeValue::Undefined => object,
                descriptors => native_define_properties(object, descriptors),
            }
        }
        (NATIVE_STANDARD_OBJECT, "defineProperty") => {
            native_define_ordinary_property(argument(0), argument(1), argument(2))
        }
        (NATIVE_STANDARD_OBJECT, "defineProperties") => {
            native_define_properties(argument(0), argument(1))
        }
        (NATIVE_STANDARD_OBJECT, "getOwnPropertyDescriptor") => {
            native_own_property_descriptor(argument(0), argument(1))
        }
        (NATIVE_STANDARD_OBJECT, "getOwnPropertyDescriptors") => {
            native_own_property_descriptors(argument(0))
        }
        (NATIVE_STANDARD_OBJECT, "getOwnPropertyNames") => native_standard_array(
            native_own_property_names(&argument(0))
                .into_iter()
                .map(NativeValue::String)
                .collect(),
        ),
        (NATIVE_STANDARD_OBJECT, "getOwnPropertySymbols") => native_standard_array(
            native_value_own_symbols(&argument(0))
                .into_iter()
                .map(NativeValue::Symbol)
                .collect(),
        ),
        (NATIVE_STANDARD_OBJECT, "setPrototypeOf") => {
            native_set_object_prototype(argument(0), argument(1))
        }
        (NATIVE_STANDARD_OBJECT, "freeze") => native_freeze_value(argument(0)),
        (NATIVE_STANDARD_OBJECT, "isFrozen") => {
            NativeValue::Boolean(native_is_frozen_value(argument(0)))
        }
        (NATIVE_STANDARD_OBJECT, "is") => {
            let (left, right) = (argument(0), argument(1));
            NativeValue::Boolean(match (&left, &right) {
                (NativeValue::Number(left), NativeValue::Number(right)) => {
                    runtime::number_same_value(*left, *right)
                }
                _ => native_value_eq(&left, &right),
            })
        }
        (NATIVE_STANDARD_OBJECT, "hasOwn") => {
            NativeValue::Boolean(native_value_has_own_key(argument(0), argument(1)))
        }
        (NATIVE_STANDARD_OBJECT, "fromEntries") => native_object_from_entries(argument(0)),
        (NATIVE_STANDARD_ARRAY, "from") => {
            let map = argument(1);
            if !matches!(map, NativeValue::Undefined) && !native_value_is_function(&map) {
                runtime::throw_type_error(format!(
                    "{} is not a function",
                    native_value_string(map)
                ));
            }
            let items = native_array_from_dynamic(argument(0));
            if matches!(map, NativeValue::Undefined) {
                return NativeValue::Array(items);
            }
            native_standard_array(
                (0..runtime::array_len(&items) as usize)
                    .map(|index| {
                        native_value_call_with_this(
                            map.clone(),
                            argument(2),
                            vec![
                                runtime::array_get(&items, index as f64),
                                NativeValue::Number(index as f64),
                            ],
                            "mapfn",
                        )
                    })
                    .collect(),
            )
        }
        (NATIVE_STANDARD_ARRAY, "of") => native_standard_array(args.clone()),
        (NATIVE_STANDARD_DATE, "now") => NativeValue::Number(runtime::date_now()),
        (NATIVE_STANDARD_DATE, "parse") => NativeValue::Number(runtime::date_parse_get_time(
            &native_value_string(argument(0)),
        )),
        (NATIVE_STANDARD_DATE, "UTC") => {
            let part = |index: usize, default: f64| {
                args.get(index)
                    .map(native_compare_number)
                    .unwrap_or(default)
            };
            NativeValue::Number(runtime::date_utc(
                part(0, f64::NAN),
                part(1, 0.0),
                part(2, 1.0),
                part(3, 0.0),
                part(4, 0.0),
                part(5, 0.0),
                part(6, 0.0),
            ))
        }
        (NATIVE_STANDARD_NUMBER, "isInteger") => NativeValue::Boolean(
            matches!(argument(0), NativeValue::Number(n) if runtime::number_is_integer(n)),
        ),
        (NATIVE_STANDARD_NUMBER, "isSafeInteger") => NativeValue::Boolean(
            matches!(argument(0), NativeValue::Number(n) if runtime::number_is_safe_integer(n)),
        ),
        (NATIVE_STANDARD_NUMBER, "isFinite") => {
            NativeValue::Boolean(matches!(argument(0), NativeValue::Number(n) if n.is_finite()))
        }
        (NATIVE_STANDARD_NUMBER, "isNaN") => {
            NativeValue::Boolean(matches!(argument(0), NativeValue::Number(n) if n.is_nan()))
        }
        (NATIVE_STANDARD_STRING, "fromCharCode") => {
            NativeValue::String(runtime::string_from_char_codes(&runtime::array_new(
                args.iter().map(native_compare_number).collect::<Vec<_>>(),
            )))
        }
        (NATIVE_STANDARD_STRING, "fromCodePoint") => {
            NativeValue::String(runtime::string_from_code_points(&runtime::array_new(
                args.iter().map(native_compare_number).collect::<Vec<_>>(),
            )))
        }
        (NATIVE_STANDARD_GLOBAL, "parseInt") => {
            let text = native_value_string(argument(0));
            let radix = match argument(1) {
                NativeValue::Undefined => 0.0,
                radix => native_compare_number(&radix),
            };
            NativeValue::Number(runtime::number_parse_int(&text, radix))
        }
        (NATIVE_STANDARD_GLOBAL, "parseFloat") => NativeValue::Number(runtime::number_parse_float(
            &native_value_string(argument(0)),
        )),
        (NATIVE_STANDARD_GLOBAL, "isNaN") => {
            NativeValue::Boolean(native_compare_number(&argument(0)).is_nan())
        }
        (NATIVE_STANDARD_GLOBAL, "isFinite") => {
            NativeValue::Boolean(native_compare_number(&argument(0)).is_finite())
        }
        (NATIVE_STANDARD_GLOBAL, "encodeURIComponent") => NativeValue::String(
            runtime::string_encode_uri_component(&native_value_string(argument(0))),
        ),
        (NATIVE_STANDARD_GLOBAL, "decodeURIComponent") => NativeValue::String(
            runtime::string_decode_uri_component(&native_value_string(argument(0))),
        ),
        (NATIVE_STANDARD_GLOBAL, "encodeURI") => NativeValue::String(runtime::string_encode_uri(
            &native_value_string(argument(0)),
        )),
        (NATIVE_STANDARD_GLOBAL, "decodeURI") => NativeValue::String(runtime::string_decode_uri(
            &native_value_string(argument(0)),
        )),
        (NATIVE_STANDARD_GLOBAL, "atob") => {
            NativeValue::String(runtime::string_atob(&native_value_string(argument(0))))
        }
        (NATIVE_STANDARD_GLOBAL, "btoa") => {
            NativeValue::String(runtime::string_btoa(&native_value_string(argument(0))))
        }
        (NATIVE_STANDARD_CRYPTO, "getRandomValues") => {
            native_crypto_get_random_values(argument(0))
        }
        (NATIVE_STANDARD_CRYPTO, "randomUUID") => {
            NativeValue::String(runtime::crypto_random_uuid())
        }
        _ => unreachable!("validated standard function"),
    }
}

/// `Function.prototype.toString`: built-ins and bound functions print the
/// native form, compiled functions their source text.
fn native_function_to_string(value: &NativeValue) -> Option<runtime::JsString> {
    if let Some(name) = native_builtin_function_name(value) {
        return Some(format!("function {name}() {{ [native code] }}").into());
    }
    match value {
        NativeValue::Bound(_) => Some(runtime::string("function () { [native code] }")),
        NativeValue::InstanceMethod(slot, _) => native_instance_method_source(*slot).map(runtime::string),
        NativeValue::Callable(function) => match function.with(native_callable_target_index) {
            Some(index) => native_function_source(index).map(runtime::string),
            None => function
                .with(native_callable_original)
                .and_then(|original| native_function_to_string(&original)),
        },
        value => native_class_source(value).map(runtime::string),
    }
}

/// The `Symbol.toStringTag` a built-in object inherits from its prototype.
fn native_builtin_tag(value: &NativeValue) -> Option<&'static str> {
    match value {
        NativeValue::Map(_) => Some("Map"),
        NativeValue::Promise(_) => Some("Promise"),
        NativeValue::ArrayBuffer(_) => Some("ArrayBuffer"),
        NativeValue::WeakRef(_) => Some("WeakRef"),
        NativeValue::FinalizationRegistry(_) => Some("FinalizationRegistry"),
        _ if native_value_is_typed_map(value) => Some("Map"),
        _ if native_value_is_set(value) => Some("Set"),
        _ if native_value_is_data_view(value) => Some("DataView"),
        _ => native_typed_array_tag(value).or_else(|| native_instance_builtin_tag(value)),
    }
}

/// `Symbol.toStringTag` of the prototypes of iterators and signals.
fn native_iterator_tag(value: &NativeValue) -> Option<&'static str> {
    match value {
        NativeValue::ArrayIterator(_) => Some("Array Iterator"),
        NativeValue::MapValuesIterator(iterator) => {
            Some(iterator.with(|iterator| native_collection_iterator_tag(iterator.kind)))
        }
        NativeValue::AbortSignal(_) => Some("AbortSignal"),
        _ if native_value_is_sync_generator(value) => Some("Generator"),
        _ if native_value_is_async_generator(value) => Some("AsyncGenerator"),
        _ => None,
    }
}

/// Built-in objects whose inherited symbol properties are all known here:
/// the iterator of indexed collections, `toStringTag` above and
/// `Function.prototype[Symbol.hasInstance]`. `None` means the question needs
/// a prototype this runtime does not model, which stays an explicit refusal.
fn native_builtin_has_symbol(value: &NativeValue, key: &runtime::JsSymbol) -> Option<bool> {
    let is = |symbol| runtime::symbol_ptr_eq(key, &runtime::symbol_well_known(symbol));
    let function = native_value_is_function(value);
    let array = native_value_is_array(value);
    let tag = native_builtin_tag(value);
    if !(function || array || tag.is_some() || matches!(value, NativeValue::Regex(_))) {
        return None;
    }
    if is(runtime::WellKnownSymbol::ToStringTag) {
        return Some(tag.is_some());
    }
    if is(runtime::WellKnownSymbol::Iterator) {
        return Some(
            array
                || native_typed_array_tag(value).is_some()
                || native_collection_kind(value).is_some(),
        );
    }
    if is(runtime::WellKnownSymbol::HasInstance) {
        return Some(function);
    }
    // The remaining well-known symbols live on specific prototypes.
    for symbol in [
        runtime::WellKnownSymbol::Species,
        runtime::WellKnownSymbol::ToPrimitive,
        runtime::WellKnownSymbol::Unscopables,
        runtime::WellKnownSymbol::Match,
        runtime::WellKnownSymbol::MatchAll,
        runtime::WellKnownSymbol::Replace,
        runtime::WellKnownSymbol::Search,
        runtime::WellKnownSymbol::Split,
        runtime::WellKnownSymbol::AsyncIterator,
    ] {
        if is(symbol) {
            return None;
        }
    }
    Some(false)
}

/// The function that iterates over a value, or the TypeError for a value that
/// is not iterable.
fn native_value_iterator_factory(value: &NativeValue, message: Option<&str>) -> NativeValue {
    let primitive = matches!(
        value,
        NativeValue::Boolean(_) | NativeValue::Number(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_)
    );
    let factory = if primitive || native_value_test(value, "nullish") {
        NativeValue::Undefined
    } else {
        native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator))
    };
    if !native_value_is_function(&factory) {
        if let Some(message) = message {
            runtime::throw_type_error(message.into());
        }
        let description = match value {
            NativeValue::Undefined => "undefined".into(),
            NativeValue::Null => "object null".into(),
            NativeValue::Boolean(value) => format!("boolean {value}"),
            NativeValue::Number(value) => format!("number {}", runtime::display_number(*value)),
            NativeValue::BigInt(_) => "bigint".into(),
            NativeValue::Symbol(_) => "symbol".into(),
            _ if native_value_test(value, "function") => "function".into(),
            _ => "object".into(),
        };
        runtime::throw_type_error(format!("{description} is not iterable (cannot read property Symbol(Symbol.iterator))"));
    }
    factory
}
/// `Object.fromEntries` over any iterable.
fn native_object_from_entries(entries: NativeValue) -> NativeValue {
    if native_value_test(&entries, "nullish") {
        runtime::throw_type_error("undefined is not iterable".into());
    }
    let entries = native_array_to_dynamic(&entries).unwrap_or_else(|| {
        if !(native_value_test(&entries, "map") || native_value_test(&entries, "set")) {
            native_value_iterator_factory(&entries, None);
        }
        native_value_iterable_drained(entries)
    });
    let object = native_ordinary_object_construct(Vec::new());
    for index in 0..runtime::array_len(&entries) as usize {
        let entry = runtime::array_get(&entries, index as f64);
        if !native_value_test(&entry, "objectInstance") {
            runtime::throw_type_error(format!(
                "Iterator value {} is not an entry object",
                native_value_string(entry)
            ));
        }
        let key = native_value_get(entry.clone(), runtime::string("0"));
        let value = native_value_get(entry, runtime::string("1"));
        if let NativeValue::Symbol(key) = key {
            native_value_symbol_set(object.clone(), key, value);
        } else {
            native_value_set(object.clone(), native_value_string(key), value);
        }
    }
    object
}
