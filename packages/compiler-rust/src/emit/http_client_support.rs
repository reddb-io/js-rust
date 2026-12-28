// node:http / node:https client requests reached as dynamic values. The
// runtime owns the connection, request serialization and response parsing;
// this file maps the ClientRequest and IncomingMessage JavaScript surfaces
// onto it. Options and events that are not ported throw JSR1031 instead of
// being ignored.

fn native_http_object(entries: Vec<(runtime::JsString, NativeValue)>) -> NativeValue {
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }))
}

fn native_http_not_ported(what: String) -> ! {
    runtime::throw_error_code(format!("js-rust: {what} is not ported"), "JSR1031")
}

fn native_http_listener(listener: &NativeValue) {
    if !native_value_is_function(listener) {
        runtime::throw_type_error_code(
            "The \"listener\" argument must be of type function".into(),
            "ERR_INVALID_ARG_TYPE",
        );
    }
}

fn native_http_trace(value: NativeValue) -> std::rc::Rc<dyn for<'a> Fn(&mut runtime::Tracer<'a>)> {
    std::rc::Rc::new(move |tracer| value.trace_native(tracer))
}

// ---- IncomingMessage (server request and client response) ----

fn native_http_incoming_chunk(chunk: runtime::JsBytes<u8>, utf8: bool) -> NativeValue {
    if utf8 {
        return NativeValue::String(runtime::bytes_to_string_checked(&chunk, &runtime::string("utf8")));
    }
    if runtime::bytes_is_buffer(&chunk) {
        native_bytes_value(chunk)
    } else {
        native_bytes_value(runtime::buffer_from_bytes(&chunk))
    }
}

fn native_http_incoming_listen(
    request: &runtime::JsHttpRequest,
    receiver: &NativeValue,
    event: &runtime::JsString,
    listener: NativeValue,
    once: bool,
) {
    native_http_listener(&listener);
    let this = receiver.clone();
    let trace = native_http_trace(NativeValue::Array(runtime::array_new(vec![listener.clone(), receiver.clone()])));
    match event.well_formed_utf8().unwrap_or("") {
        "data" => runtime::http_request_on_data(
            request,
            std::rc::Rc::new(move |chunk, utf8| {
                let _ = native_value_call_with_this(listener.clone(), this.clone(), vec![native_http_incoming_chunk(chunk, utf8)], "IncomingMessage data listener");
            }),
            trace,
            once,
        ),
        "end" => runtime::http_request_on_end(
            request,
            std::rc::Rc::new(move || {
                let _ = native_value_call_with_this(listener.clone(), this.clone(), Vec::new(), "IncomingMessage end listener");
            }),
            trace,
            once,
        ),
        "close" => runtime::http_request_on_close(
            request,
            std::rc::Rc::new(move || {
                let _ = native_value_call_with_this(listener.clone(), this.clone(), Vec::new(), "IncomingMessage close listener");
            }),
            trace,
            once,
        ),
        "aborted" => runtime::http_request_on_aborted(
            request,
            std::rc::Rc::new(move || {
                let _ = native_value_call_with_this(listener.clone(), this.clone(), Vec::new(), "IncomingMessage aborted listener");
            }),
            trace,
            once,
        ),
        // Node reports an interrupted body as `aborted` followed by an
        // ECONNRESET 'error' on the message.
        "error" => runtime::http_request_on_aborted(
            request,
            std::rc::Rc::new(move || {
                let error = runtime::error_new_code("Error", runtime::string("aborted"), "ECONNRESET");
                let value = native_caught(runtime::caught_value(error));
                let _ = native_value_call_with_this(listener.clone(), this.clone(), vec![value], "IncomingMessage error listener");
            }),
            trace,
            once,
        ),
        other => native_http_not_ported(format!("IncomingMessage event '{other}'")),
    }
}

fn native_http_incoming_value(request: runtime::JsHttpRequest) -> NativeValue {
    let headers = runtime::http_request_headers(&request)
        .into_iter()
        .map(|(name, value)| (name, NativeValue::String(value)))
        .collect::<Vec<_>>();
    let method = |index: u8| NativeValue::HttpIncomingMethod(request.clone(), index);
    let mut entries = Vec::new();
    match runtime::http_request_status_code(&request) {
        Some(status) => {
            entries.push((runtime::string("statusCode"), NativeValue::Number(status)));
            entries.push((
                runtime::string("statusMessage"),
                NativeValue::String(runtime::http_request_status_message(&request).unwrap_or_else(|| runtime::string(""))),
            ));
        }
        None => {
            entries.push((runtime::string("method"), NativeValue::String(runtime::http_request_method(&request))));
            entries.push((runtime::string("url"), NativeValue::String(runtime::http_request_url(&request))));
        }
    }
    entries.push((runtime::string("headers"), native_http_object(headers)));
    entries.push((runtime::string("httpVersion"), NativeValue::String(runtime::http_request_http_version(&request))));
    entries.push((runtime::string("on"), method(0)));
    entries.push((runtime::string("addListener"), method(0)));
    entries.push((runtime::string("once"), method(1)));
    entries.push((runtime::string("setEncoding"), method(2)));
    native_http_object(entries)
}

fn native_http_incoming_call(
    request: runtime::JsHttpRequest,
    method: u8,
    receiver: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    match method {
        0 | 1 => {
            let event = native_value_string(arg(0));
            native_http_incoming_listen(&request, &receiver, &event, arg(1), method == 1);
            receiver
        }
        2 => {
            let encoding = match arg(0) {
                NativeValue::Undefined => runtime::string("utf8"),
                value => native_value_string(value),
            };
            runtime::http_request_set_encoding(&request, &encoding);
            receiver
        }
        _ => unreachable!("validated IncomingMessage method"),
    }
}

// ---- ClientRequest ----

fn native_http_client_option_string(options: &NativeValue, key: &str) -> Option<runtime::JsString> {
    match native_value_get(options.clone(), runtime::string(key)) {
        NativeValue::Undefined | NativeValue::Null => None,
        NativeValue::String(value) => Some(value),
        other => runtime::throw_type_error_code(
            format!("The \"options.{key}\" property must be of type string. Received {}", native_value_inspect(other)),
            "ERR_INVALID_ARG_TYPE",
        ),
    }
}

fn native_http_client_request(secure: bool, input: NativeValue, callback: NativeValue) -> NativeValue {
    let callback = match callback {
        NativeValue::Undefined => None,
        value if native_value_is_function(&value) => Some(value),
        _ => native_http_not_ported("http.request(url, options) with separate options".into()),
    };
    let default_port = if secure { 443.0 } else { 80.0 };
    let mut host = runtime::string("localhost");
    let mut port = default_port;
    let mut path = runtime::string("/");
    let mut method = runtime::string("GET");
    let mut headers = Vec::new();
    let mut timeout = None;
    let mut reject_unauthorized = true;
    let mut ca = runtime::string("");
    let agent = native_http_request_agent(secure, &input);
    if let Some(value) = &agent.port {
        port = *value;
    }
    let default_port = port;
    match &input {
        NativeValue::String(_) | NativeValue::Url(_) => {
            let url = runtime::url_new(&native_value_string(input.clone()));
            let protocol = runtime::url_protocol(&url);
            let expected = agent.protocol.as_str();
            if protocol != expected {
                runtime::throw_type_error_code(
                    format!("Protocol \"{protocol}\" not supported. Expected \"{expected}\""),
                    "ERR_INVALID_PROTOCOL",
                );
            }
            host = runtime::url_hostname(&url);
            port = runtime::url_port_or(&url, default_port);
            path = runtime::string(&format!("{}{}", runtime::url_pathname(&url), runtime::url_search(&url)));
        }
        NativeValue::Object(_) | NativeValue::Record(..) => {
            for key in native_value_own_keys(&input) {
                let known = matches!(
                    key.well_formed_utf8(),
                    Some("agent" | "protocol" | "hostname" | "host" | "port" | "path" | "method" | "headers" | "timeout" | "rejectUnauthorized" | "ca")
                );
                if !known && !matches!(native_value_get(input.clone(), key.clone()), NativeValue::Undefined) {
                    native_http_not_ported(format!("http.request option '{key}'"));
                }
            }
            let expected = agent.protocol.as_str();
            let protocol = native_http_client_option_string(&input, "protocol")
                .unwrap_or_else(|| runtime::string(if secure { "https:" } else { "http:" }));
            if protocol != expected {
                runtime::throw_type_error_code(
                    format!("Protocol \"{protocol}\" not supported. Expected \"{expected}\""),
                    "ERR_INVALID_PROTOCOL",
                );
            }
            if let Some(value) = native_http_client_option_string(&input, "hostname")
                .or_else(|| native_http_client_option_string(&input, "host"))
            {
                host = value;
            }
            port = match native_value_get(input.clone(), runtime::string("port")) {
                NativeValue::Undefined | NativeValue::Null => default_port,
                NativeValue::Number(value) => value,
                NativeValue::String(value) if value.is_empty() => default_port,
                NativeValue::String(value) => runtime::number_from_string(&value),
                other => runtime::throw_type_error_code(
                    format!("The \"options.port\" property must be of type number. Received {}", native_value_inspect(other)),
                    "ERR_INVALID_ARG_TYPE",
                ),
            };
            if let Some(value) = native_http_client_option_string(&input, "path") {
                path = value;
            }
            if let Some(value) = native_http_client_option_string(&input, "method") {
                method = runtime::string(&value.to_utf8_lossy().to_ascii_uppercase());
            }
            let header_values = native_value_get(input.clone(), runtime::string("headers"));
            if !matches!(header_values, NativeValue::Undefined | NativeValue::Null) {
                let keys = native_reflect_own_keys(header_values.clone());
                for index in 0..runtime::array_len(&keys) as usize {
                    if let NativeValue::String(name) = runtime::array_get(&keys, index as f64) {
                        let value = native_value_get(header_values.clone(), name.clone());
                        if matches!(value, NativeValue::Undefined) {
                            continue;
                        }
                        headers.push(name);
                        headers.push(native_http_header_value(value));
                    }
                }
            }
            timeout = match native_value_get(input.clone(), runtime::string("timeout")) {
                NativeValue::Undefined => None,
                NativeValue::Number(value) => Some(value),
                other => runtime::throw_type_error_code(
                    format!("The \"timeout\" argument must be of type number. Received {}", native_value_inspect(other)),
                    "ERR_INVALID_ARG_TYPE",
                ),
            };
            reject_unauthorized = !matches!(native_value_get(input.clone(), runtime::string("rejectUnauthorized")), NativeValue::Boolean(false));
            if let Some(value) = native_http_client_option_string(&input, "ca") {
                ca = value;
            }
        }
        other => runtime::throw_type_error_code(
            format!("The \"url\" argument must be of type string. Received {}", native_value_inspect(other.clone())),
            "ERR_INVALID_ARG_TYPE",
        ),
    }
    // The agent's own options win when the connection is made.
    timeout = timeout.or(agent.timeout);
    reject_unauthorized = agent.reject_unauthorized.unwrap_or(reject_unauthorized);
    ca = agent.ca.clone().unwrap_or(ca);
    let headers = runtime::array_new(headers);
    let delay = timeout.unwrap_or(0.0);
    let pool = agent.pool(secure);
    let request = match &pool {
        Some(pool) if secure => {
            runtime::https_agent_client_request(pool, &host, port, &path, &method, delay, &headers, false, reject_unauthorized, &ca)
        }
        Some(pool) => runtime::http_agent_client_request(pool, &host, port, &path, &method, delay, &headers, false),
        None if secure => {
            runtime::https_client_request(&host, port, &path, &method, delay, &headers, false, reject_unauthorized, &ca)
        }
        None => runtime::http_client_request(&host, port, &path, &method, delay, &headers, false),
    };
    runtime::http_client_set_keep_alive(&request, agent.keep_alive);
    if pool.is_some() {
        let owner = agent.value.clone();
        runtime::http_client_on_close(
            &request,
            std::rc::Rc::new(move || native_http_pool_release(&owner)),
            native_http_trace(agent.value.clone()),
            true,
        );
    }
    let state = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![
            (runtime::string("timeout"), NativeValue::Array(runtime::array_new(Vec::new()))),
            (runtime::string("error"), NativeValue::Array(runtime::array_new(Vec::new()))),
            (runtime::string("armed"), NativeValue::Boolean(false)),
            (runtime::string("timer"), NativeValue::Undefined),
        ],
        hash_index: NativeHashIndex::default(),
    });
    let value = native_http_client_value(request.clone(), state.clone());
    // One runtime forwarder feeds the JavaScript 'error' listeners, so that
    // `destroy(error)` can deliver the caller's own Error object.
    let error_state = state.clone();
    let error_this = value.clone();
    runtime::http_client_on_error(
        &request,
        std::rc::Rc::new(move |error| {
            let value = native_caught(runtime::caught_value(error));
            native_http_client_emit_error(&error_state, &error_this, value);
        }),
        native_http_trace(NativeValue::Array(runtime::array_new(vec![NativeValue::Object(state.clone()), value.clone()]))),
        false,
    );
    if let Some(callback) = callback {
        native_http_client_listen(&request, &state, &value, &runtime::string("response"), callback, true);
    }
    if let Some(timeout) = timeout {
        native_http_client_set_timeout(&request, &state, &value, timeout);
    }
    value
}

fn native_http_client_value(
    request: runtime::JsHttpClientRequest,
    state: runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
) -> NativeValue {
    let method = |index: u8| NativeValue::HttpClientRequestMethod(request.clone(), state.clone(), index);
    native_http_object(vec![
        (runtime::string("on"), method(0)),
        (runtime::string("addListener"), method(0)),
        (runtime::string("once"), method(1)),
        (runtime::string("write"), method(2)),
        (runtime::string("end"), method(3)),
        (runtime::string("destroy"), method(4)),
        (runtime::string("setTimeout"), method(5)),
        (runtime::string("off"), method(6)),
        (runtime::string("removeListener"), method(6)),
    ])
}

fn native_http_client_state(state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>, key: &str) -> NativeValue {
    native_value_get(NativeValue::Object(state.clone()), runtime::string(key))
}

fn native_http_client_set_state(state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>, key: &str, value: NativeValue) {
    native_value_set(NativeValue::Object(state.clone()), runtime::string(key), value);
}

/// Call and retire (when `once`) the listeners stored under `key`; returns
/// whether any listener was registered.
fn native_http_client_emit(
    state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
    key: &str,
    receiver: &NativeValue,
    args: Vec<NativeValue>,
) -> bool {
    let NativeValue::Array(listeners) = native_http_client_state(state, key) else { return false };
    let snapshot = runtime::array_values(&listeners);
    let kept = snapshot
        .iter()
        .filter(|entry| !matches!(native_value_get((*entry).clone(), runtime::string("1")), NativeValue::Boolean(true)))
        .cloned()
        .collect::<Vec<_>>();
    native_http_client_set_state(state, key, NativeValue::Array(runtime::array_new(kept)));
    let handled = !snapshot.is_empty();
    for entry in snapshot {
        let listener = native_value_get(entry, runtime::string("0"));
        let _ = native_value_call_with_this(listener, receiver.clone(), args.clone(), "ClientRequest listener");
    }
    handled
}

fn native_http_client_timeout_fire(state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>, receiver: &NativeValue) {
    native_http_client_emit(state, "timeout", receiver, Vec::new());
}

fn native_http_client_emit_error(
    state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
    receiver: &NativeValue,
    error: NativeValue,
) {
    if !native_http_client_emit(state, "error", receiver, vec![error.clone()]) {
        runtime::throw_value(error);
    }
}

fn native_http_client_push(
    state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
    key: &str,
    listener: NativeValue,
    once: bool,
) {
    let NativeValue::Array(listeners) = native_http_client_state(state, key) else { unreachable!("ClientRequest listener table") };
    runtime::array_push(&listeners, NativeValue::Array(runtime::array_new(vec![listener, NativeValue::Boolean(once)])));
}

fn native_http_client_set_timeout(
    request: &runtime::JsHttpClientRequest,
    state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
    receiver: &NativeValue,
    delay: f64,
) {
    if !(delay.is_finite() && delay >= 0.0) {
        runtime::throw_range_error_code(
            format!("The value of \"msecs\" is out of range. It must be a non-negative finite number. Received {}", native_value_inspect(NativeValue::Number(delay))),
            "ERR_OUT_OF_RANGE",
        );
    }
    let first = !matches!(native_http_client_state(state, "armed"), NativeValue::Boolean(true));
    native_http_client_set_state(state, "armed", NativeValue::Boolean(true));
    let weak_state = state.clone();
    let this = receiver.clone();
    let listener = first.then(|| {
        let fire_state = weak_state.clone();
        let fire_this = this.clone();
        let traced = NativeValue::Array(runtime::array_new(vec![NativeValue::Object(weak_state.clone()), this.clone()]));
        (
            std::rc::Rc::new(move || native_http_client_timeout_fire(&fire_state, &fire_this)) as std::rc::Rc<dyn Fn()>,
            native_http_trace(traced),
        )
    });
    if runtime::http_client_set_timeout(request, delay, listener) {
        return;
    }
    // HTTPS: the exchange runs on a worker, so time the wait for the response
    // head here and clear the timer once a response, error or close arrives.
    if let NativeValue::Number(previous) = native_http_client_state(state, "timer") {
        runtime::timer_clear(previous);
    }
    if delay == 0.0 {
        native_http_client_set_state(state, "timer", NativeValue::Undefined);
        return;
    }
    let fire_state = state.clone();
    let fire_this = receiver.clone();
    let fire_request = request.clone();
    let timer = runtime::timer_set_timeout_handle(
        Box::new(move || {
            native_http_client_set_state(&fire_state, "timer", NativeValue::Undefined);
            if !runtime::http_client_destroyed(&fire_request) {
                native_http_client_timeout_fire(&fire_state, &fire_this);
            }
        }),
        delay,
    );
    native_http_client_set_state(state, "timer", NativeValue::Number(timer));
    if first {
        let clear = |state: runtime::Gc<NativeMap<runtime::JsString, NativeValue>>| {
            move || {
                if let NativeValue::Number(timer) = native_http_client_state(&state, "timer") {
                    runtime::timer_clear(timer);
                    native_http_client_set_state(&state, "timer", NativeValue::Undefined);
                }
            }
        };
        let on_response = clear(state.clone());
        let traced = NativeValue::Object(state.clone());
        runtime::http_client_on_response(request, std::rc::Rc::new(move |_| on_response()), native_http_trace(traced.clone()), false);
        let on_close = clear(state.clone());
        runtime::http_client_on_close(request, std::rc::Rc::new(on_close), native_http_trace(traced), false);
    }
}

fn native_http_client_listen(
    request: &runtime::JsHttpClientRequest,
    state: &runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
    receiver: &NativeValue,
    event: &runtime::JsString,
    listener: NativeValue,
    once: bool,
) {
    native_http_listener(&listener);
    let this = receiver.clone();
    let trace = native_http_trace(NativeValue::Array(runtime::array_new(vec![listener.clone(), receiver.clone()])));
    match event.well_formed_utf8().unwrap_or("") {
        "response" => runtime::http_client_on_response(
            request,
            std::rc::Rc::new(move |response| {
                let _ = native_value_call_with_this(listener.clone(), this.clone(), vec![native_http_incoming_value(response)], "ClientRequest response listener");
            }),
            trace,
            once,
        ),
        "error" => native_http_client_push(state, "error", listener, once),
        "close" => runtime::http_client_on_close(
            request,
            std::rc::Rc::new(move || {
                let _ = native_value_call_with_this(listener.clone(), this.clone(), Vec::new(), "ClientRequest close listener");
            }),
            trace,
            once,
        ),
        "timeout" => native_http_client_push(state, "timeout", listener, once),
        other => native_http_not_ported(format!("ClientRequest event '{other}'")),
    }
}

fn native_http_client_call(
    request: runtime::JsHttpClientRequest,
    state: runtime::Gc<NativeMap<runtime::JsString, NativeValue>>,
    method: u8,
    receiver: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let chunk_type_error = || -> ! {
        runtime::throw_type_error_code(
            "The \"chunk\" argument must be of type string or an instance of Buffer, TypedArray, or DataView".into(),
            "ERR_INVALID_ARG_TYPE",
        )
    };
    match method {
        0 | 1 => {
            let event = native_value_string(arg(0));
            native_http_client_listen(&request, &state, &receiver, &event, arg(1), method == 1);
            receiver
        }
        2 => {
            match arg(0) {
                NativeValue::String(chunk) => runtime::http_client_write_str(&request, &chunk),
                chunk => match native_value_bytes(&chunk) {
                    Some(bytes) => runtime::http_client_write_bytes(&request, &bytes),
                    None => chunk_type_error(),
                },
            }
            NativeValue::Boolean(true)
        }
        3 => {
            let mut callback = NativeValue::Undefined;
            match arg(0) {
                NativeValue::Undefined | NativeValue::Null => runtime::http_client_end(&request),
                NativeValue::String(chunk) => runtime::http_client_end_str(&request, &chunk),
                value if native_value_is_function(&value) => {
                    callback = value;
                    runtime::http_client_end(&request);
                }
                chunk => match native_value_bytes(&chunk) {
                    Some(bytes) => runtime::http_client_end_bytes(&request, &bytes),
                    None => chunk_type_error(),
                },
            }
            if native_value_is_function(&arg(1)) || native_value_is_function(&callback) {
                native_http_not_ported("ClientRequest.end callback".into());
            }
            receiver
        }
        4 => {
            match arg(0) {
                NativeValue::Undefined | NativeValue::Null => {}
                error => {
                    // Node emits the error on a later tick, then closes.
                    let error_state = state.clone();
                    let error_this = receiver.clone();
                    runtime::process_next_tick(Box::new(move || native_http_client_emit_error(&error_state, &error_this, error)));
                }
            }
            runtime::http_client_destroy(&request);
            receiver
        }
        5 => {
            let delay = match arg(0) {
                NativeValue::Number(value) => value,
                other => runtime::throw_type_error_code(
                    format!("The \"msecs\" argument must be of type number. Received {}", native_value_inspect(other)),
                    "ERR_INVALID_ARG_TYPE",
                ),
            };
            if native_value_is_function(&arg(1)) {
                native_http_client_listen(&request, &state, &receiver, &runtime::string("timeout"), arg(1), true);
            }
            native_http_client_set_timeout(&request, &state, &receiver, delay);
            receiver
        }
        6 => {
            let event = native_value_string(arg(0));
            let key = match event.well_formed_utf8() {
                Some("timeout") => "timeout",
                Some("error") => "error",
                _ => native_http_not_ported(format!("ClientRequest.removeListener('{event}')")),
            };
            let listener = arg(1);
            if let NativeValue::Array(listeners) = native_http_client_state(&state, key) {
                let mut values = runtime::array_values(&listeners);
                if let Some(position) = values.iter().rposition(|entry| native_value_eq(&native_value_get(entry.clone(), runtime::string("0")), &listener)) {
                    values.remove(position);
                }
                native_http_client_set_state(&state, key, NativeValue::Array(runtime::array_new(values)));
            }
            receiver
        }
        _ => unreachable!("validated ClientRequest method"),
    }
}
