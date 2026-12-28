const NATIVE_STRING_METHOD_NAMES: &[&str] = &["split", "startsWith", "slice", "includes", "endsWith", "trim", "trimStart", "trimEnd", "toLowerCase", "toUpperCase", "substring", "substr", "repeat", "charAt", "charCodeAt", "codePointAt", "indexOf", "lastIndexOf", "localeCompare", "isWellFormed", "toWellFormed", "padStart", "padEnd", "match", "replace", "normalize", "toString", "valueOf"];
// A bound function and all of its callable views share one property store.
// The weak-key association retains the store only while the bound value lives.
#[derive(Clone)]
struct NativeBoundProperties(runtime::Gc<NativeRecordData>);
impl runtime::HeapValue for NativeBoundProperties {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) { tracer.edge(&self.0); }
}
fn native_bound_properties(bound: &runtime::JsArray<NativeValue>) -> runtime::Gc<NativeRecordData> {
    let key = runtime::WeakKey::new(bound);
    if let Some(properties) = runtime::weak_map_get::<NativeBoundProperties>(&key, &key) {
        return properties.0;
    }
    let properties = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() });
    runtime::weak_map_set(&key, &key, NativeBoundProperties(properties.clone()));
    properties
}

// A callable record view shares the function's property store. The ephemeron
// retains the function while that store is reachable without introducing a
// permanent cycle between the function and its view.
#[derive(Clone)]
struct NativeCallableView {
    function: NativeValue,
    record_tags: Vec<usize>,
}
impl runtime::HeapValue for NativeCallableView {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        self.function.trace_native(tracer);
    }
}
thread_local! { static NATIVE_HAS_CALLABLE_VIEWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
fn native_callable_view(store: &runtime::Gc<NativeRecordData>) -> Option<NativeCallableView> {
    if !store.was_weak_key() || !NATIVE_HAS_CALLABLE_VIEWS.with(|flag| flag.get()) {
        return None;
    }
    let key = runtime::WeakKey::new(store);
    runtime::weak_map_get::<NativeCallableView>(&key, &key)
}
fn native_callable_attach(
    store: runtime::Gc<NativeRecordData>,
    function: NativeValue,
    tag: usize,
) -> runtime::Gc<NativeRecordData> {
    let key = runtime::WeakKey::new(&store);
    let mut view = native_callable_view(&store).unwrap_or_else(|| NativeCallableView {
        function: function.clone(),
        record_tags: Vec::new(),
    });
    if !native_value_eq(&view.function, &function) {
        runtime::throw_error_code(
            "js-rust JSR1031: callable property storage already has a different identity".into(),
            "JSR1031",
        );
    }
    if !view.record_tags.contains(&tag) {
        view.record_tags.push(tag);
    }
    runtime::weak_map_set(&key, &key, view);
    NATIVE_HAS_CALLABLE_VIEWS.with(|flag| flag.set(true));
    store
}
fn native_callable_receiver(store: &runtime::Gc<NativeRecordData>) -> NativeValue {
    native_callable_view(store)
        .map(|view| view.function)
        .unwrap_or_else(|| NativeValue::Object(store.clone()))
}
#[track_caller]
fn native_check_dictionary(value: &NativeValue, tag: usize) -> runtime::Gc<NativeRecordData> {
    if let Some(store) = native_function_properties(value) {
        return native_callable_attach(store, value.clone(), tag);
    }
    native_check_shared_record(value, tag)
}
fn native_callable_cast(value: &NativeValue, tag: usize) -> Option<runtime::Gc<NativeRecordData>> {
    let store = native_function_properties(value)?;
    native_callable_view(&store)
        .filter(|view| view.record_tags.contains(&tag))
        .map(|_| store)
}

// The prototype is an ephemeron of the instance, so it is retained while the
// instance is live without extending the instance's lifetime.
#[derive(Clone)]
struct NativeInstancePrototype(NativeValue);
impl runtime::HeapValue for NativeInstancePrototype {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        self.0.trace_native(tracer);
    }
}
fn native_instance_prototype(object: &runtime::Gc<NativeRecordData>) -> Option<NativeValue> {
    if !object.was_weak_key() {
        return None;
    }
    let key = runtime::WeakKey::new(object);
    runtime::weak_map_get::<NativeInstancePrototype>(&key, &key).map(|value| value.0)
}
fn native_set_instance_prototype(
    object: &runtime::Gc<NativeRecordData>,
    prototype: NativeValue,
) {
    let key = runtime::WeakKey::new(object);
    runtime::weak_map_set(&key, &key, NativeInstancePrototype(prototype));
}
fn native_set_object_prototype(value: NativeValue, prototype: NativeValue) -> NativeValue {
    if native_value_is_instance(&value) {
        return native_set_instance_class_prototype(value, &prototype);
    }
    let Some(object) = native_getter_store(&value) else {
        runtime::throw_type_error("Object.setPrototypeOf target must be an object".into())
    };
    // Array.prototype is itself an array.
    if !matches!(prototype, NativeValue::Null)
        && native_getter_store(&prototype).is_none()
        && !native_value_is_array(&prototype)
        && !native_value_is_function(&prototype)
        && !native_value_is_instance(&prototype)
    {
        runtime::throw_type_error("Object prototype may only be an Object or null".into());
    }
    let mut parent = native_getter_store(&prototype);
    while let Some(store) = parent {
        if store.ptr_eq(&object) {
            runtime::throw_type_error("Cyclic __proto__ value".into());
        }
        parent = native_instance_prototype(&store).as_ref().and_then(native_getter_store);
    }
    object.with_mut(|data| data.null_prototype = matches!(prototype, NativeValue::Null));
    native_set_instance_prototype(&object, prototype);
    value
}
/// Whether an object inherits from the prototype of a built-in constructor
/// that did not create it, as `Object.create(Array.prototype)` does.
fn native_inherits_builtin(value: &NativeValue, constructor: &NativeValue) -> bool {
    let parent = |value: &NativeValue| {
        native_getter_store(value).and_then(|store| native_instance_prototype(&store))
    };
    let Some(mut current) = parent(value) else {
        return false;
    };
    let prototype = native_value_get(constructor.clone(), runtime::string("prototype"));
    loop {
        if native_value_eq(&current, &prototype) {
            return true;
        }
        match parent(&current) {
            Some(next) => current = next,
            None => return false,
        }
    }
}
fn native_array_prototype_has_key(key: &runtime::JsString) -> bool {
    matches!(
        key.well_formed_utf8(),
        Some(
            "at" | "concat" | "copyWithin" | "entries" | "every" | "fill" | "filter" | "find" | "findIndex"
                | "findLast" | "findLastIndex" | "flat" | "flatMap" | "forEach" | "includes" | "indexOf"
                | "join" | "keys" | "lastIndexOf" | "length" | "map" | "pop" | "push" | "reduce"
                | "reduceRight" | "reverse" | "shift" | "slice" | "some" | "sort" | "splice"
                | "toReversed" | "toSorted" | "toSpliced" | "unshift" | "values" | "with"
        )
    ) || native_value_has_own(native_array_prototype_value(), key.clone())
        || native_object_prototype_has_key(key)
}
fn native_null_constructor() -> NativeValue {
    let prototype = NativeValue::Object(runtime::Gc::new(NativeMap { null_prototype: true, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }));
    let store = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() });
    let owner = NativeValue::Object(store.clone());
    native_define_ordinary_data_descriptor(&owner, &runtime::string("prototype"), runtime::DataDescriptor {
        value: Some(prototype), writable: Some(true), enumerable: Some(false), configurable: Some(false),
    });
    NativeValue::NullConstructor(store)
}
fn native_construct_null(constructor: NativeValue) -> NativeValue {
    let NativeValue::NullConstructor(store) = constructor else {
        runtime::throw_type_error("value is not a constructor".into());
    };
    let prototype = native_value_get(NativeValue::Object(store), runtime::string("prototype"));
    let prototype = match prototype {
        NativeValue::Object(_) | NativeValue::Record(..) => prototype,
        _ => native_object_prototype_value(),
    };
    let object = runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() });
    native_set_instance_prototype(&object, prototype);
    NativeValue::Object(object)
}

fn native_function_has_key(value: &NativeValue, key: &runtime::JsString) -> bool {
    if matches!(key.well_formed_utf8(), Some("name" | "length" | "call" | "apply" | "bind" | "caller" | "arguments"))
        || native_object_prototype_has_key(key) {
        return true;
    }
    if native_function_properties(value).is_some_and(|store| {
        store.with(|data| data.entries.iter().any(|(own, _)| own == key))
    }) || native_value_has_static(value, key)
    {
        return true;
    }
    if let NativeValue::Callable(function) = value {
        if let Some(original) = function.with(native_callable_original) {
            return native_value_has_key(original, key.clone());
        }
        return key == "prototype" && function.with(native_callable_target_index)
            .and_then(native_function_metadata).is_some_and(|(_, _, ordinary)| ordinary);
    }
    // Built-in slots are synthesized by the native implementation.
    !matches!(native_value_get(value.clone(), key.clone()), NativeValue::Undefined)
}

fn native_callable_get(function: runtime::Gc<NativeCallable>, key: runtime::JsString) -> NativeValue {
    let special = matches!(key.well_formed_utf8(), Some("name" | "length" | "prototype"));
    let own = function.with(|data| {
        data.properties.as_ref().expect("js-rust: cleared callable properties").with(|data| {
            data.entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
        })
    });
    if let Some(own) = own {
        return own;
    }
    if !special {
        if let Some(prototype) = function.with(|data| data.properties.as_ref().and_then(native_instance_prototype))
            && !matches!(prototype, NativeValue::Null)
        {
            let inherited = native_prototype_get(prototype, &key, NativeValue::Callable(function.clone()));
            if !matches!(inherited, NativeValue::Undefined) {
                return inherited;
            }
        }
        if let Some(value) = native_function_inherited(&NativeValue::Callable(function), &key) {
            return value;
        }
        native_function_missing_key(&key);
        return NativeValue::Undefined;
    }
    // During a CommonJS cycle a consumer may see the exported function
    // before the declaring module makes its first lexical F.prototype read.
    // Materialize the same object in the shared store on either path.
    if let Some((name, length, ordinary)) =
        function.with(native_callable_target_index).and_then(native_function_metadata)
    {
        return match key.well_formed_utf8() {
            Some("name") => NativeValue::String(runtime::string(name)),
            Some("length") => NativeValue::Number(length as f64),
            Some("prototype") if ordinary => {
                let string = function.with(native_callable_target_index).is_some_and(native_standard_string_function);
                let prototype = native_function_prototype(NativeValue::Callable(function));
                if string {
                    for key in NATIVE_STRING_METHOD_NAMES.iter().chain(NATIVE_STRING_HOST_METHODS) {
                        if !key.is_empty() {
                            let key = runtime::string(key);
                            native_define_ordinary_data_descriptor(&prototype, &key, runtime::DataDescriptor {
                                value: Some(native_value_get(NativeValue::String(runtime::string("")), key.clone())),
                                writable: Some(true), enumerable: Some(false), configurable: Some(true),
                            });
                        }
                    }
                }
                prototype
            }
            _ => NativeValue::Undefined,
        };
    }
    if let Some(original) = function.with(native_callable_original) {
        return native_value_get(original, key);
    }
    if key == "name" {
        return NativeValue::String(runtime::string(""));
    }
    NativeValue::Undefined
}

fn native_function_prototype(constructor: NativeValue) -> NativeValue {
    if matches!(constructor, NativeValue::WebConstructor(_)) {
        return native_value_get(constructor, runtime::string("prototype"));
    }
    let Some(store) = native_function_properties(&constructor) else {
        runtime::throw_type_error("value is not a constructor".into());
    };
    if let Some(value) = store.with(|data| {
        data.entries
            .iter()
            .find(|(key, _)| key == "prototype")
            .map(|(_, value)| value.clone())
    }) {
        return value;
    }
    let prototype = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![(runtime::string("constructor"), constructor.clone())],
        hash_index: NativeHashIndex::default(),
    }));
    // `F.prototype.constructor` is a non-enumerable own data property.
    native_define_ordinary_data_descriptor(
        &prototype,
        &runtime::string("constructor"),
        runtime::DataDescriptor {
            value: Some(constructor),
            writable: Some(true),
            enumerable: Some(false),
            configurable: Some(true),
        },
    );
    store.with_mut(|data| {
        data.entries
            .push((runtime::string("prototype"), prototype.clone()));
    });
    prototype
}

/// `value instanceof F` for an ordinary function: whether F.prototype is on
/// the prototype chain `new F()` (and Object.create) linked to the object. A
/// prototype that was never materialized can be on no chain.
// InstanceofOperator: a function's own `Symbol.hasInstance` data property
// (`Object.defineProperty(Writable, Symbol.hasInstance, { value })` in
// readable-stream) decides the result by its truthiness.
fn native_value_instanceof(value: NativeValue, constructor: NativeValue) -> bool {
    if let NativeValue::Callable(function) = &constructor {
        let key = runtime::PropertyKey::Symbol(runtime::symbol_well_known(runtime::WellKnownSymbol::HasInstance));
        let hook = function.with(|function| {
            function.properties.as_ref().and_then(|properties| {
                properties.with(|data| {
                    data.symbol_properties
                        .as_ref()
                        .and_then(|table| table.get(&key).map(|property| property.value.clone()))
                })
            })
        });
        if let Some(hook) = hook
            && !matches!(hook, NativeValue::Undefined | NativeValue::Null)
        {
            if !native_value_is_function(&hook) {
                runtime::throw_type_error("Function has non-object prototype 'undefined' in instanceof check".into());
            }
            let result = native_value_call_with_this(hook, constructor.clone(), vec![value], "Symbol.hasInstance");
            return native_value_test(&result, "truthy");
        }
    }
    native_value_instanceof_ordinary(value, constructor)
}

/// The class instance an ordinary object inherits from, as the result of
/// `Object.create(error)` does.
fn native_inherited_instance(value: &NativeValue) -> Option<NativeValue> {
    if native_value_is_instance(value) {
        return None;
    }
    let mut current = value.clone();
    while let NativeValue::Object(object) | NativeValue::Record(_, object) = &current {
        current = native_instance_prototype(object)?;
    }
    native_value_is_instance(&current).then_some(current)
}
fn native_ordinary_instanceof(value: &NativeValue, constructor: &NativeValue) -> bool {
    let Some(object) = native_getter_store(value) else {
        return false;
    };
    let Some(store) = native_function_properties(constructor) else {
        return false;
    };
    native_prototype_chain_holds(&object, &store)
}
/// Whether the `prototype` that a constructor's property store holds is on
/// `object`'s prototype chain.
fn native_prototype_chain_holds(
    object: &runtime::Gc<NativeRecordData>,
    store: &runtime::Gc<NativeRecordData>,
) -> bool {
    let Some(target) = store.with(|data| {
        data.entries
            .iter()
            .find(|(key, _)| key == "prototype")
            .map(|(_, value)| value.clone())
    }) else {
        return false;
    };
    let Some(target) = native_getter_store(&target) else {
        return false;
    };
    let mut current = native_instance_prototype(object);
    while let Some(prototype) = current.as_ref().and_then(native_getter_store) {
        if prototype.ptr_eq(&target) {
            return true;
        }
        current = native_instance_prototype(&prototype);
    }
    false
}

fn native_constructor_result_is_object(value: &NativeValue) -> bool {
    !matches!(
        value,
        NativeValue::Undefined
            | NativeValue::Null
            | NativeValue::Number(_)
            | NativeValue::BigInt(_)
            | NativeValue::Boolean(_)
            | NativeValue::String(_)
            | NativeValue::Symbol(_)
    )
}

/// Arrow functions, methods and async functions are callable but have no
/// `[[Construct]]`.
fn native_value_is_constructor(value: &NativeValue) -> bool {
    match value {
        NativeValue::Callable(function) => match function.with(native_callable_original) {
            Some(original) => native_value_is_constructor(&original),
            None => function
                .with(native_callable_target_index)
                .and_then(native_function_metadata)
                .is_none_or(|(_, _, ordinary)| ordinary),
        },
        _ => native_value_is_function(value),
    }
}

fn native_construct_callable(constructor: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if let NativeValue::Host(owner, name) = constructor {
        return native_host_construct(owner, name);
    }
    if matches!(constructor, NativeValue::WebConstructor(52)) {
        let map = native_new_weak_map();
        if let Some(source) = args.first().filter(|v| !matches!(v, NativeValue::Null | NativeValue::Undefined)) {
            for pair in native_value_apply_arguments(source) {
                let key = native_value_get(pair.clone(), runtime::string("0"));
                let value = native_value_get(pair, runtime::string("1"));
                native_weak_map_invoke(&map, "set", &[key, value]);
            }
        }
        return map;
    }
    if matches!(constructor, NativeValue::WebConstructor(53)) {
        let set = native_new_weak_set();
        if let Some(source) = args
            .first()
            .filter(|v| !matches!(v, NativeValue::Null | NativeValue::Undefined))
        {
            for value in native_value_apply_arguments(source) {
                native_weak_set_invoke(&set, "add", &[value]);
            }
        }
        return set;
    }
    if let Some(error) = native_builtin_error_call(&constructor, &args) {
        return error;
    }
    if let Some(value) = native_standard_construct(&constructor, &args) {
        return value;
    }
    if let Some(value) = native_construct_class(&constructor, &args) {
        return value;
    }
    if matches!(constructor, NativeValue::ObjectConstructor) {
        return native_ordinary_object_construct(args);
    }
    if matches!(constructor, NativeValue::RegexConstructor) {
        return native_regex_construct(args, true);
    }
    if matches!(constructor, NativeValue::WebConstructor(9)) {
        // new alias(length), new alias(values) and new alias(buffer, offset, length)
        // use the same storage and conversions as a direct Uint8Array call.
        let mut args = args.into_iter();
        let first = args.next().unwrap_or(NativeValue::Undefined);
        if let NativeValue::ArrayBuffer(buffer) = first {
            let offset = match args.next() {
                None | Some(NativeValue::Undefined) => 0.0,
                Some(value) => native_compare_number(&value),
            };
            let length = match args.next() {
                None | Some(NativeValue::Undefined) => None,
                Some(value) => Some(native_compare_number(&value)),
            };
            return native_bytes_value(runtime::bytes_typed_view::<u8>(&buffer, offset, length));
        }
        return native_bytes_value(native_u8_from_dynamic(first));
    }
    if matches!(constructor, NativeValue::DateConstructor) {
        let ms = match args.as_slice() {
            [] => runtime::date_now(),
            [NativeValue::Date(date)] => runtime::date_value_time(date),
            [NativeValue::String(text)] => runtime::date_parse_get_time(text),
            [value] => runtime::date_new_ms(native_compare_number(value)),
            _ => {
                let n = |index, default| args.get(index).map(native_compare_number).unwrap_or(default);
                runtime::date_new_components(n(0, 0.), n(1, 0.), n(2, 1.), n(3, 0.), n(4, 0.), n(5, 0.), n(6, 0.))
            }
        };
        return NativeValue::Date(runtime::date_value_new(ms));
    }
    if native_buffer_is_species(&constructor) {
        return native_fast_buffer_construct(args);
    }
    if let NativeValue::Wasm(NativeWasm::Static(index)) = constructor {
        return native_wasm_construct(index, args);
    }
    if let NativeValue::Zlib(zlib) = &constructor
        && let Some(value) = native_zlib_construct(zlib, args.clone())
    {
        return value;
    }
    if !native_value_is_function(&constructor) {
        runtime::throw_type_error("value is not a constructor".into());
    }
    if !native_value_is_constructor(&constructor) {
        let name = native_value_string(native_value_get(constructor, runtime::string("name")));
        runtime::throw_type_error(format!(
            "{} is not a constructor",
            if name.is_empty() { "value".into() } else { name.to_utf8_lossy().to_owned() }
        ));
    }
    let prototype = match native_function_prototype(constructor.clone()) {
        value if native_getter_store(&value).is_some() => value,
        _ => native_object_prototype_value(),
    };
    let object = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    });
    let key = runtime::WeakKey::new(&object);
    runtime::weak_map_set(&key, &key, NativeInstancePrototype(prototype));
    let receiver = NativeValue::Object(object);
    let result = native_value_call_with_this(
        constructor,
        receiver.clone(),
        args,
        "constructor",
    );
    if native_constructor_result_is_object(&result) {
        result
    } else {
        receiver
    }
}
