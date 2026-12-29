// Native Fetch values reuse the runtime HTTP request handle.  No JavaScript
// engine or source island participates in request or response processing.
fn native_abort_controller_new() -> NativeValue {
    let signal = runtime::abort_controller_new::<NativeValue>();
    let controller = native_literal_object(Vec::new());
    // Both belong to the prototype, so neither is an enumerable own property.
    for (key, value) in [
        ("signal", NativeValue::AbortSignal(signal.clone())),
        ("abort", NativeValue::AbortControllerAbort(signal)),
    ] {
        native_define_ordinary_data_descriptor(&controller, &runtime::string(key), runtime::DataDescriptor {
            value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    controller
}

fn native_text_decoder_label(value: NativeValue) -> f64 {
    if matches!(value, NativeValue::Undefined) { return -1.0; }
    let text = native_value_string(value);
    let label = text.to_utf8_lossy();
    lookup_text_decoder_encoding(&label).unwrap_or_else(|| {
        runtime::throw_range_error_code(
            format!("The \"{label}\" encoding is not supported"),
            "ERR_ENCODING_NOT_SUPPORTED",
        )
    })
}

/// `decoder.decode(input, { stream })` on a decoder without a static type.
fn native_text_decoder_decode(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if !native_is_text_decoder(&receiver) {
        runtime::throw_type_error_code(
            "Value of \"this\" must be of type TextDecoder".into(),
            "ERR_INVALID_THIS",
        );
    }
    let field = |name: &str| {
        native_value_get(
            receiver.clone(),
            runtime::JsString::from(format!("\0js-rust.textDecoder.{name}")),
        )
    };
    let number = |name: &str| match field(name) {
        NativeValue::Number(value) => value,
        _ => unreachable!("js-rust: TextDecoder state"),
    };
    let input = match args.first() {
        None | Some(NativeValue::Undefined) => runtime::bytes_alloc::<u8>(0.0),
        Some(value) => native_value_view_bytes(value).unwrap_or_else(|| {
            runtime::throw_type_error_code(
                "The \"list\" argument must be an instance of SharedArrayBuffer, ArrayBuffer or ArrayBufferView.".into(),
                "ERR_INVALID_ARG_TYPE",
            )
        }),
    };
    let stream = match args.get(1) {
        None | Some(NativeValue::Undefined | NativeValue::Null) => false,
        Some(options) => native_value_test(
            &native_value_get(options.clone(), runtime::string("stream")),
            "truthy",
        ),
    };
    NativeValue::String(runtime::text_decode_selected(
        number("handle"),
        &input,
        stream,
        matches!(field("fatal"), NativeValue::Boolean(true)),
        number("encoding"),
    ))
}

fn native_transform_stream_new(source: NativeValue) -> NativeValue {
    let readable = runtime::web_stream_manual();
    let controller = NativeValue::WebBytesController(readable.clone());
    let state = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: true, symbol_properties: None,
        entries: vec![
            (runtime::string("source"), source.clone()),
            (runtime::string("controller"), controller.clone()),
        ],
        hash_index: NativeHashIndex::default(),
    }));
    let sink = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: true, symbol_properties: None,
        entries: vec![
            (runtime::string("write"), NativeValue::WritableMethod(Box::new(state.clone()), 4)),
            (runtime::string("close"), NativeValue::WritableMethod(Box::new(state.clone()), 5)),
            (runtime::string("abort"), NativeValue::WritableMethod(Box::new(state), 6)),
        ],
        hash_index: NativeHashIndex::default(),
    }));
    if !matches!(source, NativeValue::Undefined) {
        let start = native_value_get(source.clone(), runtime::string("start"));
        if !matches!(start, NativeValue::Undefined) {
            let result = native_value_call_with_this(start, source, vec![controller], "TransformStream start");
            if let NativeValue::Promise(promise) = result {
                let started = runtime::promise_view_map(&promise, |_| runtime::bytes_empty());
                runtime::web_stream_start(&readable, &started);
            }
        }
    }
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("readable"), NativeValue::WebBytesStream(readable)),
            (runtime::string("writable"), native_writable_stream_new(sink)),
        ],
        hash_index: NativeHashIndex::default(),
    }))
}

fn native_transform_sink(state: NativeValue, method: u8, mut args: Vec<NativeValue>) -> NativeValue {
    let source = native_value_get(state.clone(), runtime::string("source"));
    let controller = native_value_get(state, runtime::string("controller"));
    let NativeValue::WebBytesController(stream) = &controller else { unreachable!() };
    if method == 6 {
        runtime::web_stream_error(stream, runtime::caught_value(args.pop().unwrap_or(NativeValue::Undefined)));
        return NativeValue::Undefined;
    }
    let name = if method == 4 { "transform" } else { "flush" };
    let callback = if matches!(source, NativeValue::Undefined) { NativeValue::Undefined }
        else { native_value_get(source.clone(), runtime::string(name)) };
    let result = if matches!(callback, NativeValue::Undefined) {
        if method == 4 {
            let bytes = native_fetch_body_bytes(args.pop().unwrap_or(NativeValue::Undefined))
                .unwrap_or_else(|| runtime::throw_type_error("Expected a byte chunk".into()));
            runtime::web_stream_enqueue(stream, bytes);
        }
        NativeValue::Undefined
    } else {
        args.push(controller.clone());
        native_value_call_with_this(callback, source, args, name)
    };
    if method == 5 {
        if let NativeValue::Promise(promise) = &result {
            runtime::promise_then_traced(promise, stream.clone(), |stream, outcome| match outcome {
                Ok(_) if runtime::web_stream_readable(&stream) => runtime::web_stream_close(&stream),
                Err(error) => runtime::web_stream_error(&stream, error),
                _ => {}
            });
        } else if runtime::web_stream_readable(stream) {
            runtime::web_stream_close(stream);
        }
    }
    result
}

fn native_abort_signal_static(method: u8, args: Vec<NativeValue>) -> NativeValue {
    match method {
        0 => {
            if args.len() != 1 {
                runtime::throw_type_error("AbortSignal.timeout requires one delay".into());
            }
            let delay = native_compare_number(&args[0]);
            NativeValue::AbortSignal(runtime::abort_signal_timeout(
                delay,
                native_abort_reason("TimeoutError", "The operation was aborted due to timeout"),
            ))
        }
        1 => {
            if args.len() != 1 {
                runtime::throw_type_error("AbortSignal.any requires one signal sequence".into());
            }
            let signals = native_value_apply_arguments(&args[0])
                .into_iter()
                .map(|value| match value {
                    NativeValue::AbortSignal(signal) => signal,
                    _ => runtime::throw_type_error(
                        "AbortSignal.any entries must be AbortSignals".into(),
                    ),
                })
                .collect();
            NativeValue::AbortSignal(runtime::abort_signal_any(signals))
        }
        2 => {
            if args.len() > 1 {
                runtime::throw_type_error("AbortSignal.abort accepts at most one reason".into());
            }
            NativeValue::AbortSignal(runtime::abort_signal_new_aborted(match args.first() {
                None | Some(NativeValue::Undefined) => {
                    native_abort_reason("AbortError", "This operation was aborted")
                }
                Some(reason) => reason.clone(),
            }))
        }
        _ => unreachable!("native AbortSignal static method"),
    }
}

fn native_header_bytes(value: &runtime::JsString) {
    use runtime::JsStringSource;
    if let Some((index, unit)) = value.utf16_units().enumerate().find(|(_, unit)| *unit > 255) {
        runtime::throw_type_error(format!(
            "Cannot convert argument to a ByteString because the character at index {index} has a value of {unit} which is greater than 255."
        ));
    }
}

fn native_header_name(method: &str, name: &runtime::JsString) {
    native_header_bytes(name);
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
        runtime::throw_type_error(format!("Headers.{method}: \"{name}\" is an invalid header name."));
    }
}

fn native_header_pair(method: &str, name: &runtime::JsString, value: &runtime::JsString) -> runtime::JsString {
    native_header_bytes(value);
    native_header_name(method, name);
    // Fetch trims HTTP whitespace, preserving other ByteString characters.
    let trimmed = value.trim_matches([' ', '\t', '\r', '\n']);
    if trimmed.contains(['\0', '\r', '\n']) {
        runtime::throw_type_error(format!("Headers.{method}: \"{trimmed}\" is an invalid header value."));
    }
    runtime::string(trimmed)
}

fn native_fetch_headers(value: NativeValue) -> runtime::JsArray<runtime::JsString> {
    let headers = match value {
        NativeValue::Headers(headers) => headers,
        value => {
            let NativeValue::Headers(headers) = native_headers_new(value) else { unreachable!() };
            headers
        }
    };
    runtime::array_new(runtime::http_request_headers(&headers).into_iter()
        .flat_map(|(name, value)| [name, value]).collect())
}

/// `new URLSearchParams(init)`: a sequence of pairs, a record or a query string.
fn native_search_params_from(init: NativeValue) -> NativeValue {
    let params = runtime::search_params_new();
    let iterator = |value: &NativeValue| {
        native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::Iterator))
    };
    let absent = |value: &NativeValue| matches!(value, NativeValue::Undefined | NativeValue::Null);
    match &init {
        NativeValue::Undefined | NativeValue::Null => {}
        NativeValue::SearchParams(source) => {
            for index in 0..runtime::search_params_size(source) as usize {
                let index = index as f64;
                runtime::search_params_append(
                    &params,
                    &runtime::search_params_key_at(source, index),
                    &runtime::search_params_value_at(source, index),
                );
            }
        }
        _ if !native_constructor_result_is_object(&init) => {
            return NativeValue::SearchParams(runtime::search_params_parse(&native_value_string(init)));
        }
        _ if absent(&iterator(&init)) => {
            let NativeValue::Array(keys) = native_value_keys(init.clone()) else { unreachable!() };
            for index in 0..runtime::array_len(&keys) as usize {
                let key = native_value_string(runtime::array_get(&keys, index as f64));
                let value = native_value_string(native_value_get(init.clone(), key.clone()));
                runtime::search_params_append(&params, &key, &value);
            }
        }
        _ => {
            if !native_value_is_function(&iterator(&init)) {
                runtime::throw_type_error_code("Query pairs must be iterable".into(), "ERR_ARG_NOT_ITERABLE");
            }
            let pairs = native_value_iterable_drained(init);
            for index in 0..runtime::array_len(&pairs) as usize {
                let pair = runtime::array_get(&pairs, index as f64);
                let items = (native_constructor_result_is_object(&pair)
                    && native_value_is_function(&iterator(&pair)))
                .then(|| native_value_iterable_drained(pair))
                .filter(|items| runtime::array_len(items) == 2.0)
                .unwrap_or_else(|| {
                    runtime::throw_type_error_code(
                        "Each query pair must be an iterable [name, value] tuple".into(),
                        "ERR_INVALID_TUPLE",
                    )
                });
                runtime::search_params_append(
                    &params,
                    &native_value_string(runtime::array_get(&items, 0.0)),
                    &native_value_string(runtime::array_get(&items, 1.0)),
                );
            }
        }
    }
    NativeValue::SearchParams(params)
}

fn native_headers_new(init: NativeValue) -> NativeValue {
    let response = runtime::fetch_response_new_empty();
    let append = |name: NativeValue, value: NativeValue| {
        let name = native_value_string(name);
        let value = native_header_pair("append", &name, &native_value_string(value));
        runtime::http_request_header_append(&response, &name, &value);
    };
    match init {
        NativeValue::Undefined => {}
        NativeValue::Headers(source) => {
            for (name, value) in runtime::http_request_headers(&source) {
                runtime::http_request_header_append(&response, &name, &value);
            }
        }
        NativeValue::Object(object) | NativeValue::Record(_, object) => {
            let entries = object.with(|data| data.entries.clone());
            for (name, value) in entries {
                append(NativeValue::String(name), value);
            }
        }
        sequence if native_value_is_array(&sequence) => {
            for pair in native_value_apply_arguments(&sequence) {
                if !native_value_is_array(&pair) {
                    runtime::throw_type_error("Headers sequence entries must be pairs".into());
                }
                let values = native_value_apply_arguments(&pair);
                if values.len() != 2 {
                    runtime::throw_type_error("Headers sequence entries must contain exactly two items".into());
                }
                append(values[0].clone(), values[1].clone());
            }
        }
        _ => runtime::throw_type_error(
            "Headers initializer must be a Headers object, string record, or sequence of pairs".into(),
        ),
    }
    NativeValue::Headers(response)
}

fn native_request_new(input: NativeValue, init: NativeValue) -> NativeValue {
    let source = match &input {
        NativeValue::FetchRequest(request) => Some(request),
        _ => None,
    };
    let url = if let Some(request) = source {
        runtime::http_request_url(request)
    } else {
        let text = native_value_string(input.clone());
        let url = runtime::url_parse(&text)
            .unwrap_or_else(|| runtime::throw_type_error(format!("Failed to parse URL from {text}")));
        if !runtime::url_username(&url).is_empty() || !runtime::url_password(&url).is_empty() {
            runtime::throw_type_error("Request cannot be constructed from a URL that includes credentials".into());
        }
        runtime::url_href(&url)
    };
    let read = |name: &str| match &init {
        NativeValue::Undefined | NativeValue::Null => NativeValue::Undefined,
        NativeValue::Object(_) | NativeValue::Record(..) => native_value_get(init.clone(), runtime::string(name)),
        _ => runtime::throw_type_error("Request init must be an object".into()),
    };
    let method = match read("method") {
        NativeValue::Undefined => source.map(runtime::http_request_method).unwrap_or_else(|| runtime::string("GET")),
        value => {
            let method = native_value_string(value);
            if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
                runtime::throw_type_error(format!("'{method}' is not a valid HTTP method."));
            }
            let upper = method.to_ascii_uppercase();
            match upper.as_str() {
                "CONNECT" | "TRACE" | "TRACK" => runtime::throw_type_error(format!("'{method}' HTTP method is unsupported.")),
                "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT" => runtime::string(&upper),
                _ => method,
            }
        }
    };
    let headers = match read("headers") {
        NativeValue::Undefined if source.is_some() => source.unwrap().clone(),
        value => {
            let NativeValue::Headers(headers) = native_headers_new(value) else { unreachable!() };
            headers
        }
    };
    let body = read("body");
    let inherits = matches!(body, NativeValue::Undefined | NativeValue::Null);
    if (method == "GET" || method == "HEAD")
        && (!inherits || source.is_some_and(|s| !runtime::fetch_body_is_null(s)))
    {
        runtime::throw_type_error("Request with GET/HEAD method cannot have body.".into());
    }
    let mut content_type = None;
    let bytes = match body {
        NativeValue::Undefined | NativeValue::Null => source.and_then(runtime::fetch_take_buffered_body),
        NativeValue::String(text) => {
            content_type = Some("text/plain;charset=UTF-8");
            Some(runtime::buffer_from_string(&text, &runtime::string("utf8")))
        }
        NativeValue::SearchParams(params) => {
            content_type = Some("application/x-www-form-urlencoded;charset=UTF-8");
            Some(runtime::buffer_from_string(&runtime::search_params_to_string(&params), &runtime::string("utf8")))
        }
        value => Some(native_fetch_body_bytes(value).unwrap_or_else(|| {
            runtime::throw_type_error("JSR1031: unsupported native Request body".into())
        })),
    };
    let request = runtime::fetch_request_new(&url, &method, &headers, bytes.as_ref());
    if let Some(content_type) = content_type {
        native_default_content_type(&request, content_type);
    }
    NativeValue::FetchRequest(request)
}

fn native_default_content_type(value: &runtime::JsHttpRequest, content_type: &str) {
    let name = runtime::string("content-type");
    if !runtime::http_request_header_has(value, &name) {
        runtime::http_request_header_append(value, &name, &runtime::string(content_type));
    }
}

fn native_response_new(body: NativeValue, init: NativeValue) -> NativeValue {
    native_response_with_type(body, init, "text/plain;charset=UTF-8")
}

fn native_response_with_type(body: NativeValue, init: NativeValue, content_type: &str) -> NativeValue {
    let has_body = !matches!(&body, NativeValue::Undefined | NativeValue::Null);
    let is_text = matches!(&body, NativeValue::String(_));
    let response = match body {
        NativeValue::Undefined | NativeValue::Null => runtime::fetch_response_new_empty(),
        NativeValue::String(body) => runtime::fetch_response_new_text(&body),
        NativeValue::ArrayBuffer(body) => runtime::fetch_response_new_bytes(&body),
        NativeValue::WebBytesStream(stream) => {
            runtime::fetch_response_new_stream(&stream, |bytes| bytes)
        }
        _ => runtime::throw_type_error(
            "Response body must be null, a string, an ArrayBuffer, or a native ReadableStream of bytes".into(),
        ),
    };
    let read = |name: &str| match &init {
        NativeValue::Undefined | NativeValue::Null => NativeValue::Undefined,
        NativeValue::Object(_) | NativeValue::Record(..) => {
            native_value_get(init.clone(), runtime::string(name))
        }
        _ => runtime::throw_type_error("Response init must be an object".into()),
    };
    let status = match read("status") {
        NativeValue::Undefined => 200.0,
        value => native_compare_number(&value),
    };
    if status.fract() != 0.0 || !(200.0..=599.0).contains(&status) {
        runtime::throw_range_error(format!(
            "init[\"status\"] must be in the range of 200 to 599, inclusive: {status}"
        ));
    }
    let status_text = match read("statusText") {
        NativeValue::Undefined => runtime::empty_string(),
        value => native_value_string(value),
    };
    let headers = native_fetch_headers(read("headers"));
    if has_body && matches!(status, 204.0 | 205.0 | 304.0) {
        runtime::throw_type_error(format!("Response constructor: Invalid response status code {status}"));
    }
    runtime::fetch_response_apply_init(&response, status, &status_text, &headers);
    if is_text {
        native_default_content_type(&response, content_type);
    }
    NativeValue::HttpResponse(response)
}

fn native_response_static(method: &str, args: Vec<NativeValue>) -> NativeValue {
    let first = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let init = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    if method == "json" {
        let json = runtime::native_json_stringify(vec![first]);
        if matches!(json, NativeValue::Undefined) {
            runtime::throw_type_error("Value is not JSON serializable".into());
        }
        return native_response_with_type(json, init, "application/json");
    }
    let url = native_value_string(first);
    let url = runtime::url_parse(&url)
        .unwrap_or_else(|| runtime::throw_type_error(format!("Failed to parse URL from {url}")));
    let status = match init {
        NativeValue::Undefined => 302.0,
        value => native_compare_number(&value),
    };
    if !matches!(status, 301.0 | 302.0 | 303.0 | 307.0 | 308.0) {
        runtime::throw_range_error(format!("Invalid status code {status}"));
    }
    let response = runtime::fetch_response_new_empty();
    let headers = runtime::array_new(vec![runtime::string("location"), runtime::url_href(&url)]);
    runtime::fetch_response_apply_init(&response, status, &runtime::empty_string(), &headers);
    NativeValue::HttpResponse(response)
}

fn native_fetch_call(args: Vec<NativeValue>) -> NativeValue {
    if args.is_empty() || args.len() > 2 {
        runtime::throw_type_error("fetch requires one input and an optional init".into());
    }
    let target = runtime::promise_new();
    let result = target.clone();
    runtime::promise_run_segment(&result, || {
        let init = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
        let NativeValue::FetchRequest(request) = native_request_new(args[0].clone(), init) else { unreachable!() };
        let url = runtime::http_request_url(&request);
        let method = runtime::http_request_method(&request);
        let headers = native_fetch_headers(NativeValue::Headers(request.clone()));
        let body = runtime::fetch_take_buffered_body(&request);
        let source = runtime::fetch_start(&url, &method, &headers, body.as_ref());
        runtime::promise_then(&source, Box::new(move |outcome| match outcome {
            Ok(response) => { let _ = runtime::promise_fulfill(&target, NativeValue::HttpResponse(response)); }
            Err(reason) => { let _ = runtime::promise_reject(&target, reason); }
        }));
    });
    NativeValue::Promise(result)
}

fn native_fetch_request_get(request: runtime::JsHttpRequest, key: &runtime::JsString) -> NativeValue {
    match key.well_formed_utf8().unwrap_or("") {
        "method" => NativeValue::String(runtime::http_request_method(&request)),
        "url" | "bodyUsed" | "headers" | "body" => native_fetch_response_get(request, key),
        _ => native_value_missing_kind(key, "Request"),
    }
}

fn native_fetch_response_get(
    response: runtime::JsHttpRequest,
    key: &runtime::JsString,
) -> NativeValue {
    match key.well_formed_utf8().unwrap_or("") {
        "status" => NativeValue::Number(runtime::http_request_status_code(&response).unwrap_or(0.0)),
        "statusText" => NativeValue::String(
            runtime::http_request_status_message(&response).unwrap_or_else(runtime::empty_string),
        ),
        "url" => NativeValue::String(runtime::http_request_url(&response)),
        "ok" => {
            let status = runtime::http_request_status_code(&response).unwrap_or(0.0);
            NativeValue::Boolean((200.0..300.0).contains(&status))
        }
        "bodyUsed" => NativeValue::Boolean(runtime::http_request_fetch_body_used(&response)),
        "headers" => NativeValue::Headers(response),
        "body" => runtime::fetch_response_body_stream(&response)
            .map(NativeValue::WebBytesStream)
            .unwrap_or(NativeValue::Null),
        _ => native_value_missing_kind(key, "Response"),
    }
}

fn native_fetch_body_invoke(
    response: runtime::JsHttpRequest,
    request: bool,
    method: &str,
    _args: Vec<NativeValue>,
) -> NativeValue {
    if method == "clone" {
        let copy = runtime::fetch_clone_buffered(&response);
        return if request { NativeValue::FetchRequest(copy) } else { NativeValue::HttpResponse(copy) };
    }
    let target = runtime::promise_new();
    let result = target.clone();
    match method {
        "text" | "json" => {
            let json = method == "json";
            let source = runtime::fetch_response_text(&response);
            runtime::promise_then(&source, Box::new(move |outcome| match outcome {
                Ok(value) => runtime::promise_run_segment(&target, || {
                    let text = NativeValue::String(value);
                    let value = if json { runtime::native_json_parse(vec![text]) } else { text };
                    let _ = runtime::promise_fulfill(&target, value);
                }),
                Err(reason) => { let _ = runtime::promise_reject(&target, reason); }
            }));
        }
        "arrayBuffer" => {
            let source = runtime::fetch_response_bytes(&response);
            runtime::promise_then(&source, Box::new(move |outcome| match outcome {
                Ok(value) => { let _ = runtime::promise_fulfill(&target, NativeValue::ArrayBuffer(value)); }
                Err(reason) => { let _ = runtime::promise_reject(&target, reason); }
            }));
        }
        _ => runtime::throw_type_error(format!("Response.{method} is not supported")),
    }
    NativeValue::Promise(result)
}

fn native_headers_get(response: runtime::JsHttpRequest, key: &runtime::JsString) -> NativeValue {
    let headers = runtime::http_request_headers(&response);
    if key == "length" {
        return NativeValue::Number(headers.len() as f64);
    }
    if let Ok(index) = key.parse::<usize>()
        && key == index.to_string()
    {
        return headers.get(index).map(|(name, value)| {
            NativeValue::Array(runtime::array_new(vec![
                NativeValue::String(name.clone()),
                NativeValue::String(value.clone()),
            ]))
        }).unwrap_or(NativeValue::Undefined);
    }
    native_value_missing_kind(key, "Headers")
}

fn native_headers_invoke(
    response: runtime::JsHttpRequest,
    method: &str,
    args: Vec<NativeValue>,
) -> NativeValue {
    let string = |index: usize| {
        args.get(index)
            .cloned()
            .map(native_value_string)
            .unwrap_or_else(|| runtime::string("undefined"))
    };
    match (method, args.len()) {
        ("get" | "has" | "delete", 1) => {
            let name = string(0);
            native_header_name(method, &name);
            match method {
                "get" => runtime::fetch_response_header(&response, &name)
                    .map(NativeValue::String)
                    .unwrap_or(NativeValue::Null),
                "has" => NativeValue::Boolean(runtime::http_request_header_has(&response, &name)),
                _ => {
                    runtime::http_request_header_delete(&response, &name);
                    NativeValue::Undefined
                }
            }
        }
        ("append" | "set", 2) => {
            let name = string(0);
            let value = native_header_pair(method, &name, &string(1));
            if method == "append" {
                runtime::http_request_header_append(&response, &name, &value);
            } else {
                runtime::http_request_header_set(&response, &name, &value);
            }
            NativeValue::Undefined
        }
        ("forEach", 1 | 2) => {
            let callback = args[0].clone();
            if !native_value_is_function(&callback) {
                runtime::throw_type_error("Headers.forEach callback is not a function".into());
            }
            let this_arg = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            let mut headers = runtime::http_request_headers(&response);
            headers.sort_by(|(left, _), (right, _)| left.cmp(right));
            for (key, value) in headers {
                native_value_call_with_this(
                    callback.clone(),
                    this_arg.clone(),
                    vec![
                        NativeValue::String(value),
                        NativeValue::String(key),
                        NativeValue::Headers(response.clone()),
                    ],
                    "Headers.forEach callback",
                );
            }
            NativeValue::Undefined
        }
        _ => runtime::throw_type_error(format!("Headers.{method} is not supported")),
    }
}
