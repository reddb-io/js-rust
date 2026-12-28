// Node exposes parsed pairs as own data properties on a null-prototype
// dictionary. Repeated key values remain arrays in insertion order.
fn native_querystring_parse(input: NativeValue) -> NativeValue {
    let mut entries = Vec::new();
    if let NativeValue::String(text) = input {
        let pairs = runtime::querystring_parse(
            &text, &runtime::string("&"), &runtime::string("="), 1000.,
        );
        for (key, value) in runtime::map_string_entries_js_order(&pairs) {
            let value = match value {
                runtime::QuerystringParsedValue::String(value) => NativeValue::String(value),
                runtime::QuerystringParsedValue::Strings(values) => NativeValue::Array(
                    runtime::array_new(runtime::array_values(&values).into_iter().map(NativeValue::String).collect()),
                ),
            };
            entries.push((key, value));
        }
    }
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: true,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }))
}

// Native erased Map operations retain owning handles; no source execution.
fn native_value_same_key(a: &NativeValue, b: &NativeValue) -> bool {
    native_value_eq(a, b)
        || matches!((a,b), (NativeValue::Number(a), NativeValue::Number(b)) if a.is_nan() && b.is_nan())
}
fn native_map_key(key: NativeValue) -> NativeValue {
    match key {
        NativeValue::Number(n) if n == 0.0 => NativeValue::Number(0.0),
        key => key,
    }
}
fn native_value_key_hash(key: &NativeValue) -> Option<u64> {
    match key {
        NativeValue::Undefined => Some(native_hash_key(&0_u8)),
        NativeValue::Null => Some(native_hash_key(&1_u8)),
        NativeValue::Boolean(value) => Some(native_hash_key(&(2_u8, value))),
        NativeValue::Number(value) => Some(native_number_key_hash(*value) ^ 3),
        NativeValue::String(value) => Some(native_hash_key(value) ^ 4),
        _ => None,
    }
}
fn native_bind(target: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if !native_value_is_function(&target) {
        runtime::throw_type_error("Bind must be called on a function".into());
    }
    let mut values = vec![
        target,
        args.first().cloned().unwrap_or(NativeValue::Undefined),
    ];
    values.extend(args.into_iter().skip(1));
    NativeValue::Bound(runtime::array_new(values))
}
struct NativeReadableStreamSource {
    source: NativeValue,
    pull: bool,
    cancel: bool,
}
impl runtime::Trace for NativeReadableStreamSource {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        self.source.trace_native(tracer);
    }
}
impl runtime::WebStreamSource<runtime::JsBytes<u8>> for NativeReadableStreamSource {
    fn pull(
        &self,
        stream: &runtime::JsWebStream<runtime::JsBytes<u8>>,
    ) -> runtime::JsPromise<runtime::JsBytes<u8>> {
        if !self.pull {
            return runtime::promise_resolved(runtime::bytes_empty());
        }
        let callback = native_value_get(self.source.clone(), runtime::string("pull"));
        let result = native_value_call_with_this(
            callback,
            self.source.clone(),
            vec![NativeValue::WebBytesController(stream.clone())],
            "ReadableStream pull",
        );
        match result {
            NativeValue::Promise(promise) => {
                runtime::promise_view_map(&promise, |_| runtime::bytes_empty())
            }
            _ => runtime::promise_resolved(runtime::bytes_empty()),
        }
    }
    fn cancel(&self, reason: runtime::JsBytes<u8>) -> runtime::JsPromise<runtime::JsBytes<u8>> {
        if !self.cancel {
            return runtime::promise_resolved(runtime::bytes_empty());
        }
        let callback = native_value_get(self.source.clone(), runtime::string("cancel"));
        let result = native_value_call_with_this(
            callback,
            self.source.clone(),
            vec![NativeValue::ArrayBuffer(reason)],
            "ReadableStream cancel",
        );
        match result {
            NativeValue::Promise(promise) => {
                runtime::promise_view_map(&promise, |_| runtime::bytes_empty())
            }
            _ => runtime::promise_resolved(runtime::bytes_empty()),
        }
    }
    fn has_pull(&self) -> bool {
        self.pull
    }
}
fn native_readable_stream_new(source: NativeValue, high_water_mark: f64) -> NativeValue {
    if matches!(source, NativeValue::Undefined | NativeValue::Null) {
        return NativeValue::WebBytesStream(runtime::web_stream_manual());
    }
    let start = native_value_get(source.clone(), runtime::string("start"));
    let pull = native_value_get(source.clone(), runtime::string("pull"));
    let cancel = native_value_get(source.clone(), runtime::string("cancel"));
    for (name, callback) in [("start", &start), ("pull", &pull), ("cancel", &cancel)] {
        if !matches!(callback, NativeValue::Undefined) && !native_value_is_function(callback) {
            runtime::throw_type_error(format!("ReadableStream {name} must be callable"));
        }
    }
    let stream = runtime::web_stream_new_with_limit(std::rc::Rc::new(NativeReadableStreamSource {
        source: source.clone(),
        pull: !matches!(pull, NativeValue::Undefined),
        cancel: !matches!(cancel, NativeValue::Undefined),
    }), high_water_mark);
    let started = if matches!(start, NativeValue::Undefined) {
        runtime::promise_resolved(runtime::bytes_empty())
    } else {
        match native_value_call_with_this(
            start,
            source,
            vec![NativeValue::WebBytesController(stream.clone())],
            "ReadableStream start",
        ) {
            NativeValue::Promise(promise) => {
                runtime::promise_view_map(&promise, |_| runtime::bytes_empty())
            }
            _ => runtime::promise_resolved(runtime::bytes_empty()),
        }
    };
    runtime::web_stream_start(&stream, &started);
    NativeValue::WebBytesStream(stream)
}
/// A canonical array index property key.
fn native_canonical_index(key: &runtime::JsString) -> Option<usize> {
    let text = key.well_formed_utf8()?;
    if text.is_empty()
        || (text.len() > 1 && text.starts_with('0'))
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

/// Integer-indexed reads and the view members of a `class X extends
/// Uint8Array` instance come from its typed array.
fn native_byte_subclass_get(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    let index = native_canonical_index(key);
    if index.is_none() {
        let name = key.well_formed_utf8()?;
        if !matches!(name, "length" | "byteLength" | "byteOffset")
            || native_byte_subclass_declares(value, name)
        {
            return None;
        }
    }
    let bytes = native_byte_subclass_bytes(value)?;
    Some(match index {
        Some(index) if index < runtime::bytes_len_usize(&bytes) => {
            NativeValue::Number(runtime::bytes_get_usize(&bytes, index))
        }
        Some(_) => NativeValue::Undefined,
        None => native_value_get(native_bytes_value(bytes), key.clone()),
    })
}

/// Whether `method` on this instance is the typed array one it inherits.
fn native_byte_subclass_inherits(value: &NativeValue, method: &str) -> bool {
    matches!(value, NativeValue::Instance(_))
        && matches!(
            method,
            "set" | "subarray" | "slice" | "fill" | "copyWithin" | "indexOf" | "includes" | "at"
                | "join" | "toString"
        )
        && native_byte_subclass_bytes(value).is_some()
        && !native_byte_subclass_declares(value, method)
}

/// Typed array methods inherited by a `class X extends Uint8Array` instance.
/// `subarray` and `slice` construct the receiver's own class over the result,
/// and the methods that return `this` keep the instance.
fn native_byte_subclass_invoke(
    recv: &NativeValue,
    method: &str,
    args: &[NativeValue],
) -> Option<NativeValue> {
    let bytes = native_byte_subclass_bytes(recv)?;
    if matches!(method, "subarray" | "slice") {
        let part = native_bytes_invoke(&bytes, method, args)
            .and_then(|part| native_value_bytes(&part))?;
        let constructor = native_value_get(recv.clone(), runtime::string("constructor"));
        return Some(native_byte_subclass_species(
            constructor,
            NativeValue::ArrayBuffer(runtime::bytes_array_buffer(&part)),
            NativeValue::Number(runtime::bytes_byte_offset(&part)),
            NativeValue::Number(runtime::bytes_len(&part)),
        ));
    }
    let value = match native_bytes_invoke(&bytes, method, args) {
        Some(value) => value,
        None => native_typed_invoke(&native_bytes_value(bytes), method, args)?,
    };
    Some(if matches!(method, "fill" | "copyWithin") {
        recv.clone()
    } else {
        value
    })
}

/// Integer-indexed writes reach the typed array; out of range ones are ignored.
fn native_byte_subclass_set(
    value: &NativeValue,
    key: &runtime::JsString,
    field: &NativeValue,
) -> bool {
    let Some(index) = native_canonical_index(key) else {
        return false;
    };
    let Some(bytes) = native_byte_subclass_bytes(value) else {
        return false;
    };
    let number = native_compare_number(field);
    if index < runtime::bytes_len_usize(&bytes) {
        runtime::bytes_set_usize(&bytes, index, number);
    }
    true
}

/// The `{ read, written }` result of `TextEncoder.prototype.encodeInto`.
fn native_text_encode_into(
    source: &runtime::JsString,
    destination: &runtime::JsBytes<u8>,
) -> NativeValue {
    let (read, written) = runtime::text_encode_into(source, destination);
    let mut entries = Vec::with_capacity(2);
    js_data_set(&mut entries, runtime::string("read"), NativeValue::Number(read));
    js_data_set(
        &mut entries,
        runtime::string("written"),
        NativeValue::Number(written),
    );
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }))
}

/// Reading an `AsyncLocalStorage` method as a value would need a bound native
/// function; refuse loudly instead of yielding `undefined`.
fn native_async_storage_read_guard(value: &NativeValue, key: &runtime::JsString) {
    if native_async_storage_handle(value).is_some()
        && matches!(
            key.well_formed_utf8(),
            Some("run" | "getStore" | "enterWith" | "exit" | "disable")
        )
    {
        runtime::throw_error_code(
            "js-rust JSR1031: an AsyncLocalStorage method read as a value is not ported".into(),
            "JSR1031",
        );
    }
}

/// The context operations of an erased `AsyncLocalStorage`.
fn native_async_storage_invoke(
    handle: f64,
    method: &str,
    args: &[NativeValue],
) -> Option<NativeValue> {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    Some(match method {
        "getStore" => {
            runtime::async_local_get::<NativeValue>(handle).unwrap_or(NativeValue::Undefined)
        }
        "enterWith" => {
            runtime::async_local_enter_with::<NativeValue>(handle, argument(0));
            NativeValue::Undefined
        }
        "run" => {
            let callback = argument(1);
            let rest = args.iter().skip(2).cloned().collect();
            let _context = runtime::async_local_run::<NativeValue>(handle, argument(0));
            native_value_call(callback, rest, "AsyncLocalStorage.run")
        }
        "exit" => {
            let rest = args.iter().skip(1).cloned().collect();
            let _context = runtime::async_local_exit::<NativeValue>(handle);
            native_value_call(argument(0), rest, "AsyncLocalStorage.exit")
        }
        "disable" => {
            runtime::async_local_disable::<NativeValue>(handle);
            NativeValue::Undefined
        }
        _ => return None,
    })
}

fn native_value_method(recv: NativeValue, method: &str) -> NativeValue {
    if native_map_subclass_storage(&recv, method).is_some() {
        return recv;
    }
    if native_byte_subclass_inherits(&recv, method) {
        return recv;
    }
    if matches!(method, "run" | "getStore" | "enterWith" | "exit" | "disable")
        && native_async_storage_handle(&recv).is_some()
    {
        return recv;
    }
    if native_dom_event_method(&recv, method) || native_emitter_method(&recv, method) {
        return recv;
    }
    if native_value_is_async_generator(&recv) && matches!(method, "next" | "return" | "throw") {
        return recv;
    }
    if let Some(bytes) = native_value_bytes(&recv)
        && native_bytes_has_method(&bytes, method)
    {
        return recv;
    }
    if native_typed_has_method(&recv, method) {
        return recv;
    }
    if native_crypto_hash_has_method(&recv, method) {
        return recv;
    }
    if matches!(&recv, NativeValue::Regex(_)) && method == "test" {
        return recv;
    }
    if matches!(&recv, NativeValue::String(_)) && method == "concat" {
        return recv;
    }
    if matches!(&recv, NativeValue::Array(_)) && method == "slice" {
        return recv;
    }
    if matches!(&recv, NativeValue::ArrayBuffer(_)) && method == "slice" {
        return recv;
    }
    if let NativeValue::Promise(promise) = &recv
        && let Some(value) = native_promise_own(promise, &runtime::string(method))
    {
        return value;
    }
    if native_value_is_set(&recv) && native_set_method_name(method) {
        return recv;
    }
    if native_value_is_typed_map(&recv) && matches!(method, "get" | "set" | "has" | "delete" | "clear" | "keys" | "values" | "entries" | "forEach") {
        return recv;
    }
    if native_object_prototype_query(&recv, method) {
        return recv;
    }
    if matches!(&recv, NativeValue::ArrayIterator(_)) && method == "next" {
        return recv;
    }
    if native_value_is_array(&recv) && method == "sort" {
        return recv;
    }
    if matches!(&recv, NativeValue::Number(_))
        && matches!(
            method,
            "toString" | "toFixed" | "toExponential" | "toPrecision" | "valueOf"
        )
    {
        return recv;
    }
    if matches!(&recv, NativeValue::BigInt(_) | NativeValue::String(_))
        && matches!(method, "toString" | "valueOf")
    {
        return recv;
    }
    if native_value_is_function(&recv) && matches!(method, "call" | "apply" | "bind") {
        return recv;
    }
    if matches!(&recv, NativeValue::Promise(_)) && matches!(method, "then" | "catch" | "finally") {
        return recv;
    }
    if matches!(&recv, NativeValue::HttpResponse(_) | NativeValue::FetchRequest(_))
        && matches!(method, "text" | "arrayBuffer" | "json" | "clone")
    {
        return recv;
    }
    if matches!(&recv, NativeValue::WebConstructor(6)) && matches!(method, "json" | "redirect") {
        return recv;
    }
    if matches!(&recv, NativeValue::Headers(_))
        && matches!(
            method,
            "get" | "has" | "append" | "set" | "delete" | "forEach"
        )
    {
        return recv;
    }
    if matches!(&recv, NativeValue::WebBytesStream(_))
        && matches!(method, "getReader" | "pipeThrough")
    {
        return recv;
    }
    if matches!(&recv, NativeValue::WebBytesReader(_))
        && matches!(method, "read" | "cancel" | "releaseLock")
    {
        return recv;
    }
    if matches!(&recv, NativeValue::WebBytesController(_))
        && matches!(method, "enqueue" | "close" | "error" | "terminate")
    {
        return recv;
    }
    if matches!(&recv, NativeValue::WebTextStream(_)) && method == "getReader" {
        return recv;
    }
    if matches!(&recv, NativeValue::WebTextReader(_))
        && matches!(method, "read" | "cancel" | "releaseLock")
    {
        return recv;
    }
    if matches!(&recv, NativeValue::Map(_))
        && matches!(method, "get" | "set" | "has" | "delete" | "clear" | "keys" | "values" | "entries" | "forEach")
    {
        recv
    } else {
        native_value_get(recv, method.into())
    }
}
fn native_value_invoke(
    holder: NativeValue,
    recv: NativeValue,
    method: &str,
    args: Vec<NativeValue>,
    name: &str,
) -> NativeValue {
    // `groups.get(key)` on an erased Map subclass instance: the Map member
    // runs on the backing Map; `set` still returns the instance.
    if let Some(map) = native_map_subclass_storage(&recv, method) {
        if method == "forEach" {
            return native_map_for_each(&NativeValue::Map(map), recv, args);
        }
        let inner = NativeValue::Map(map);
        let inner_holder = native_value_method(inner.clone(), method);
        let result = native_value_invoke(inner_holder, inner, method, args, name);
        return if method == "set" { recv } else { result };
    }
    if let Some(handle) = native_async_storage_handle(&recv)
        && let Some(value) = native_async_storage_invoke(handle, method, &args)
    {
        return value;
    }
    // keys/values/entries/forEach on any erased Map representation.
    if matches!(method, "keys" | "values" | "entries" | "forEach")
        && let Some(cursor) = native_map_cursor(&recv)
    {
        if method == "forEach" {
            return native_map_for_each(&recv, recv.clone(), args);
        }
        return NativeValue::MapValuesIterator(runtime::Gc::new(NativeMapValuesIterator {
            cursor: Some(cursor),
            owner: Some(recv),
            kind: match method { "keys" => 1, "entries" => 2, _ => 0 },
        }));
    }
    if let Some(value) = native_dom_event_invoke(&recv, method) {
        return value;
    }
    if let Some(value) = native_emitter_invoke(&recv, method, &args) {
        return value;
    }
    if let Some(bytes) = native_value_bytes(&recv)
        && let Some(value) = native_bytes_invoke(&bytes, method, &args)
    {
        return value;
    }
    if native_byte_subclass_inherits(&recv, method)
        && let Some(value) = native_byte_subclass_invoke(&recv, method, &args)
    {
        return value;
    }
    if let Some(value) = native_typed_invoke(&recv, method, &args) {
        return value;
    }
    if let Some(value) = native_crypto_hash_invoke(&recv, method, &args) {
        return value;
    }
    if let NativeValue::Promise(promise) = &recv
        && matches!(method, "then" | "catch")
    {
        // `dispatcher.close().then(...)` on an erased Promise (undici).
        let (fulfilled, rejected) = if method == "then" {
            (args.first().cloned(), args.get(1).cloned())
        } else {
            (None, args.first().cloned())
        };
        return native_promise_then_call(promise.clone(), fulfilled, rejected);
    }
    if let NativeValue::ArrayBuffer(storage) = &recv
        && method == "slice"
    {
        // buffer-from's `obj.slice(byteOffset, byteOffset + length)`.
        let bound = |index: usize| match args.get(index) {
            None | Some(NativeValue::Undefined) => None,
            Some(value) => Some(native_compare_number(value)),
        };
        return NativeValue::ArrayBuffer(runtime::array_buffer_slice(storage, bound(0), bound(1)));
    }
    if matches!(&recv, NativeValue::Regex(_)) && method == "exec" {
        return native_regex_exec_call(recv, args);
    }
    if let NativeValue::Regex(regex) = &recv
        && method == "test"
    {
        // `rule[0].test(software)` on an erased RegExp (ssh2's
        // getCompatFlags): ToString of the argument, then RegExp.prototype.test.
        let text = native_value_string(args.first().cloned().unwrap_or(NativeValue::Undefined));
        return NativeValue::Boolean(runtime::regex_test(regex, &text));
    }
    if let Some(value) = native_typed_map_invoke(&recv, method, &args) {
        return value;
    }
    if let Some(value) = native_set_invoke(&recv, method, &args) {
        return value;
    }
    if native_object_prototype_query(&recv, method) {
        // Object.prototype.hasOwnProperty / propertyIsEnumerable on an
        // erased object that does not shadow them.
        let key = native_value_string(args.first().cloned().unwrap_or(NativeValue::Undefined));
        let target = native_object_prototype_target(&recv);
        return NativeValue::Boolean(if method == "hasOwnProperty" {
            native_value_has_own(target, key)
        } else {
            native_value_own_keys(&target).contains(&key)
        });
    }
    if native_value_is_async_generator(&recv) {
        return native_value_async_generator_invoke(recv, method, args);
    }
    if let NativeValue::ArrayIterator(iterator) = &recv {
        if method != "next" {
            runtime::throw_type_error(format!("{} is not a function", name));
        }
        return match runtime::array_iterator_next_or(iterator, NativeValue::Undefined) {
            Some(runtime::ArrayIteratorItem::Value(value)) => native_iterator_result(value, false),
            Some(runtime::ArrayIteratorItem::Key(key)) => {
                native_iterator_result(NativeValue::Number(key), false)
            }
            Some(runtime::ArrayIteratorItem::Entry(key, value)) => native_iterator_result(
                NativeValue::Array(runtime::array_new(vec![NativeValue::Number(key), value])),
                false,
            ),
            None => native_iterator_result(NativeValue::Undefined, true),
        };
    }
    if method == "concat" && let NativeValue::String(mut result) = recv {
        for item in args {
            result = runtime::string_concat(&result, &native_value_string(item));
        }
        return NativeValue::String(result);
    }
    if method == "slice" && let NativeValue::Array(array) = &recv {
        let start = args.first().map(native_compare_number).unwrap_or(0.0);
        let end = args.get(1).filter(|v| !matches!(v, NativeValue::Undefined))
            .map(native_compare_number).unwrap_or(f64::INFINITY);
        return NativeValue::Array(runtime::array_slice(array, start, end));
    }
    if method == "sort" && native_value_is_array(&holder) {
        return match args.first() {
            None | Some(NativeValue::Undefined) => native_value_sort_default(holder),
            Some(comparator) if native_value_is_function(comparator) => {
                native_value_sort_with(holder, comparator.clone())
            }
            _ => runtime::throw_type_error(
                "The comparison function must be either a function or undefined".into(),
            ),
        };
    }
    if let NativeValue::Number(value) = &recv {
        let argument = |default: f64| match args.first() {
            None | Some(NativeValue::Undefined) => default,
            Some(value) => native_compare_number(value),
        };
        return match method {
            "valueOf" => recv,
            "toString" => {
                NativeValue::String(runtime::number_to_radix_string(*value, argument(10.0)))
            }
            "toFixed" => NativeValue::String(runtime::number_to_fixed(*value, argument(0.0))),
            "toExponential" => NativeValue::String(match args.first() {
                None | Some(NativeValue::Undefined) => runtime::number_to_exponential(*value),
                Some(_) => runtime::number_to_exponential_digits(*value, argument(0.0)),
            }),
            "toPrecision" => NativeValue::String(match args.first() {
                None | Some(NativeValue::Undefined) => {
                    runtime::number_to_radix_string(*value, 10.0)
                }
                Some(_) => runtime::number_to_precision(*value, argument(1.0)),
            }),
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if matches!(&recv, NativeValue::String(_)) && matches!(method, "toString" | "valueOf") {
        // String.prototype.toString/valueOf return the primitive itself.
        return recv;
    }
    if let NativeValue::BigInt(value) = &recv {
        return match method {
            "valueOf" => recv,
            "toString" => {
                let radix = match args.first() {
                    None | Some(NativeValue::Undefined) => 10.0,
                    Some(value) => native_compare_number(value),
                };
                NativeValue::String(runtime::bigint_to_string_radix(value, radix))
            }
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if let NativeValue::WebBytesStream(stream) = &recv {
        return match method {
            "getReader" if args.is_empty() => {
                NativeValue::WebBytesReader(runtime::web_stream_get_reader(stream))
            }
            "pipeThrough" if args.len() == 1 => match &args[0] {
                NativeValue::TextDecoderStream(decoder) => {
                    NativeValue::WebTextStream(runtime::web_text_decoder_stream(stream, *decoder))
                }
                NativeValue::Object(_) => native_pipe_transform(stream, args[0].clone()),
                _ => runtime::throw_type_error(
                    "ReadableStream.pipeThrough requires a native TransformStream".into(),
                ),
            },
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if let NativeValue::WebBytesReader(reader) = &recv {
        return match method {
            "read" if args.is_empty() => {
                let source = runtime::web_reader_read(reader);
                NativeValue::Promise(runtime::promise_view_map(&source, native_web_read_result))
            }
            "cancel" => {
                let source = runtime::web_reader_cancel(reader, runtime::bytes_empty::<u8>());
                NativeValue::Promise(runtime::promise_view_map(&source, |_| {
                    NativeValue::Undefined
                }))
            }
            "releaseLock" if args.is_empty() => {
                runtime::web_reader_release(reader);
                NativeValue::Undefined
            }
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if let NativeValue::WebBytesController(stream) = &recv {
        return match method {
            "enqueue" if args.len() == 1 => {
                let bytes = native_fetch_body_bytes(args[0].clone()).unwrap_or_else(|| {
                    runtime::throw_type_error(
                        "ReadableStream byte controller requires a Uint8Array chunk".into(),
                    )
                });
                runtime::web_stream_enqueue(stream, bytes);
                NativeValue::Undefined
            }
            "close" | "terminate" if args.is_empty() => {
                runtime::web_stream_close(stream);
                NativeValue::Undefined
            }
            "error" => {
                let reason = args.first().cloned().unwrap_or(NativeValue::Undefined);
                runtime::web_stream_error(stream, runtime::caught_value(reason));
                NativeValue::Undefined
            }
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if let NativeValue::WebTextStream(stream) = &recv {
        return match method {
            "getReader" if args.is_empty() => {
                NativeValue::WebTextReader(runtime::web_stream_get_reader(stream))
            }
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if let NativeValue::WebTextReader(reader) = &recv {
        return match method {
            "read" if args.is_empty() => {
                let source = runtime::web_reader_read(reader);
                NativeValue::Promise(runtime::promise_view_map(
                    &source,
                    native_web_text_read_result,
                ))
            }
            "cancel" => {
                let source = runtime::web_reader_cancel(reader, runtime::string(""));
                NativeValue::Promise(runtime::promise_view_map(&source, |_| {
                    NativeValue::Undefined
                }))
            }
            "releaseLock" if args.is_empty() => {
                runtime::web_reader_release(reader);
                NativeValue::Undefined
            }
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        };
    }
    if native_value_is_function(&holder) && matches!(method, "call" | "apply" | "bind")
        && let Some(own) = native_function_shadow(&holder, &runtime::string(method))
    {
        return native_value_call_with_this(own, holder, args, name);
    }
    if native_value_is_function(&holder) && method == "bind" {
        return native_bind(holder, args);
    }
    if native_value_is_function(&holder) && matches!(method, "call" | "apply") {
        let receiver = args.first().cloned().unwrap_or(NativeValue::Undefined);
        let args = if method == "call" {
            args.into_iter().skip(1).collect()
        } else {
            match args.get(1) {
                None | Some(NativeValue::Null | NativeValue::Undefined) => vec![],
                Some(value) => native_value_apply_arguments(value),
            }
        };
        return native_value_call_with_this(holder, receiver, args, name);
    }
    if matches!(&recv, NativeValue::WebConstructor(6)) && matches!(method, "json" | "redirect") {
        return native_response_static(method, args);
    }
    if let NativeValue::HttpResponse(response) = recv {
        return native_fetch_body_invoke(response, false, method, args);
    }
    if let NativeValue::FetchRequest(request) = recv {
        return native_fetch_body_invoke(request, true, method, args);
    }
    if let NativeValue::Headers(response) = recv {
        return native_headers_invoke(response, method, args);
    }
    if let NativeValue::Promise(promise) = recv {
        return NativeValue::Promise(match method {
            "then" => native_promise_then(promise, args),
            // Promise.prototype.catch(onRejected) is then(undefined, onRejected).
            "catch" => native_promise_then(
                promise,
                vec![NativeValue::Undefined, args.into_iter().next().unwrap_or(NativeValue::Undefined)],
            ),
            "finally" => native_promise_finally(promise, args),
            _ => runtime::throw_type_error(format!("{} is not a function", name)),
        });
    }
    if let NativeValue::Map(map) = recv {
        let key = args.first().cloned().unwrap_or(NativeValue::Undefined);
        match method {
            "get" => js_map_get(
                &map,
                &key,
                native_value_key_hash(&key),
                native_value_same_key,
            )
            .unwrap_or(NativeValue::Undefined),
            "has" => NativeValue::Boolean(js_map_has(
                &map,
                &key,
                native_value_key_hash(&key),
                native_value_same_key,
            )),
            "delete" => NativeValue::Boolean(js_map_delete(
                &map,
                &key,
                native_value_key_hash(&key),
                native_value_same_key,
            )),
            "set" => {
                let value = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
                let key = native_map_key(key);
                let hash = native_value_key_hash(&key);
                js_map_set(&map, key, value, hash, native_value_same_key);
                NativeValue::Map(map)
            }
            "clear" => {
                js_map_clear(&map);
                NativeValue::Undefined
            }

            _ => runtime::throw_type_error(format!(
                "js-rust: native Map method {} is not supported yet",
                method
            )),
        }
    } else {
        native_value_call_with_this(recv, holder, args, name)
    }
}

fn native_object_prototype_query(recv: &NativeValue, method: &str) -> bool {
    matches!(method, "hasOwnProperty" | "propertyIsEnumerable")
        && matches!(
            recv,
            NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::BufferConstructor(_)
        )
        && !native_value_has_own(native_object_prototype_target(recv), runtime::string(method))
}

/// The ordinary object that holds `recv`'s own properties.
fn native_object_prototype_target(recv: &NativeValue) -> NativeValue {
    match recv {
        NativeValue::BufferConstructor(store) => NativeValue::Object(store.clone()),
        other => other.clone(),
    }
}

/// `Map.prototype.forEach` over a live dynamic Map: entries added during the
/// walk are visited and the owner (a Map subclass instance when delegated) is
/// the third callback argument.
fn native_map_for_each(map: &NativeValue, owner: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let mut args = args.into_iter();
    let callback = args.next().unwrap_or(NativeValue::Undefined);
    let this_arg = args.next().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {
        runtime::throw_type_error(format!("{} is not a function", native_value_inspect(callback)));
    }
    let cursor = native_map_cursor(map).expect("Map.forEach receiver is a Map");
    loop {
        let index = cursor.index.get();
        let Some((key, value)) = native_map_entry_at(map, index) else {
            break;
        };
        cursor.index.set(index + 1);
        native_value_call_with_this(callback.clone(), this_arg.clone(), vec![value, key, owner.clone()], "Map.forEach");
    }
    NativeValue::Undefined
}

const NATIVE_DATE_METHODS: &[&str] = &["toString", "toISOString", "getTime", "valueOf", "getFullYear", "getUTCFullYear", "getMonth", "getUTCMonth", "getDate", "getUTCDate", "getDay", "getUTCDay", "getHours", "getUTCHours", "getMinutes", "getUTCMinutes", "getSeconds", "getUTCSeconds", "getMilliseconds", "getUTCMilliseconds", "getTimezoneOffset", "setTime", "setFullYear", "setMonth", "setDate", "setHours", "setMinutes", "setSeconds", "setMilliseconds", "setUTCFullYear", "setUTCMonth", "setUTCDate", "setUTCHours", "setUTCMinutes", "setUTCSeconds", "setUTCMilliseconds"];
fn native_date_method(key: &runtime::JsString) -> Option<NativeValue> {
    let key = key.well_formed_utf8()?;
    NATIVE_DATE_METHODS.iter().position(|name| *name == key).map(|i| NativeValue::DateMethod(i as u8))
}
fn native_date_call(index: u8, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let NativeValue::Date(ref value) = receiver else {
        runtime::throw_type_error("this is not a Date object.".into());
    };
    let method = NATIVE_DATE_METHODS[index as usize];
    if let Some(setter) = method.strip_prefix("set") {
        let utc = setter.starts_with("UTC");
        let first = match setter.trim_start_matches("UTC") {
            "FullYear" => 0,
            "Month" => 1,
            "Date" => 2,
            "Hours" => 3,
            "Minutes" => 4,
            "Seconds" => 5,
            "Milliseconds" => 6,
            "Time" => 7,
            _ => unreachable!(),
        };
        let count = match first {
            0..=2 => 3 - first,
            7 => 1,
            _ => 7 - first,
        };
        let args: Vec<_> = args.iter().take(count).map(native_compare_number).collect();
        return NativeValue::Number(runtime::date_value_set(value, utc, first, &args));
    }
        let milliseconds = runtime::date_value_time(value);
        match method {
            "toString" => NativeValue::String(runtime::date_value_to_string(value)),
            "toISOString" => NativeValue::String(runtime::date_to_iso(milliseconds)),
            "getTime" | "valueOf" => NativeValue::Number(milliseconds),
            "getFullYear" => NativeValue::Number(runtime::date_get_full_year(milliseconds, false)),
            "getUTCFullYear" => {
                NativeValue::Number(runtime::date_get_full_year(milliseconds, true))
            }
            "getMonth" => NativeValue::Number(runtime::date_get_month(milliseconds, false)),
            "getUTCMonth" => NativeValue::Number(runtime::date_get_month(milliseconds, true)),
            "getDate" => NativeValue::Number(runtime::date_get_date(milliseconds, false)),
            "getUTCDate" => NativeValue::Number(runtime::date_get_date(milliseconds, true)),
            "getDay" => NativeValue::Number(runtime::date_get_day(milliseconds, false)),
            "getUTCDay" => NativeValue::Number(runtime::date_get_day(milliseconds, true)),
            "getHours" => NativeValue::Number(runtime::date_get_hours(milliseconds, false)),
            "getUTCHours" => NativeValue::Number(runtime::date_get_hours(milliseconds, true)),
            "getMinutes" => NativeValue::Number(runtime::date_get_minutes(milliseconds, false)),
            "getUTCMinutes" => NativeValue::Number(runtime::date_get_minutes(milliseconds, true)),
            "getSeconds" => NativeValue::Number(runtime::date_get_seconds(milliseconds, false)),
            "getUTCSeconds" => NativeValue::Number(runtime::date_get_seconds(milliseconds, true)),
            "getMilliseconds" | "getUTCMilliseconds" => {
                NativeValue::Number(runtime::date_get_milliseconds(milliseconds))
            }
            "getTimezoneOffset" => {
                NativeValue::Number(runtime::date_get_timezone_offset(milliseconds))
            }
            _ => unreachable!(),
        }
}
