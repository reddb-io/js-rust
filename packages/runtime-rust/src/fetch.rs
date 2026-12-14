// The static Fetch API is a thin Web-shaped layer over the native HTTP
// client. Responses reuse the incoming-message handle: it already owns the
// response head, buffers unread bytes, and participates in heap tracing.

pub fn fetch_response_new_text(body: &JsString) -> JsHttpRequest {
    Gc::new(HttpRequestData {
        fetch_response: true,
        fetch_body_used: false,
        fetch_body_locked: false,
        fetch_stream_body: None,
        fetch_null_body: false,
        socket: None,
        method: empty_string(),
        url: empty_string(),
        http10: false,
        status_code: Some(200.0),
        status_message: Some(empty_string()),
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
        ended: false,
        aborted: false,
        destroyed: false,
        close_emitted: false,
        finish_pending: true,
        paused: false,
        flowing: false,
        encoding_utf8: false,
        data_listeners: Vec::new(),
        end_listeners: Vec::new(),
        aborted_listeners: Vec::new(),
        close_listeners: Vec::new(),
    })
}

pub fn fetch_response_new_bytes(body: &JsBytes<u8>) -> JsHttpRequest {
    let response = fetch_response_new_text(&empty_string());
    response.with_mut(|response| response.body = bytes_u8_values(body));
    response
}

pub fn fetch_response_apply_init(
    response: &JsHttpRequest,
    status: f64,
    status_text: &JsString,
    headers: &JsArray<JsString>,
) {
    response.with_mut(|response| {
        response.status_code = Some(status);
        response.status_message = Some(status_text.clone());
        response.headers.clear();
        let values = array_values(headers);
        for pair in values.as_chunks::<2>().0 {
            response.headers.push((
                pair[0].clone(),
                pair[0].to_ascii_lowercase().into(),
                pair[1].clone(),
            ));
        }
    });
}

pub fn fetch_response_new_empty() -> JsHttpRequest {
    let response = fetch_response_new_text(&empty_string());
    response.with_mut(|r| r.fetch_null_body = true);
    response
}

pub fn fetch_request_new(
    url: &JsString,
    method: &JsString,
    headers: &JsHttpRequest,
    body: Option<&JsBytes<u8>>,
) -> JsHttpRequest {
    let request = body.map_or_else(fetch_response_new_empty, fetch_response_new_bytes);
    request.with_mut(|data| {
        data.method = method.clone();
        data.url = url.clone();
        data.status_code = None;
        data.status_message = None;
        data.headers = headers.with(|source| source.headers.clone());
    });
    request
}

// Only a constructed body can be copied synchronously. A live socket or a
// caller-supplied ReadableStream needs a tee, never a copy of its current queue.
fn fetch_check_buffered_body(source: &JsHttpRequest) {
    if http_request_fetch_body_used(source) || fetch_body_locked(source)
        || fetch_response_web_body::<JsBytes<u8>>(source).as_ref().is_some_and(web_stream_locked)
    {
        throw_type_error("Body is unusable: Body has already been read".into());
    }
    if source.with(|data| data.socket.is_some() || !data.finish_pending) {
        throw_type_error("JSR1031: cloning a streaming Fetch body requires ReadableStream.tee".into());
    }
}

pub fn fetch_clone_buffered(source: &JsHttpRequest) -> JsHttpRequest {
    fetch_check_buffered_body(source);
    let copy = fetch_response_new_empty();
    source.with(|data| copy.with_mut(|dest| {
        dest.method = data.method.clone();
        dest.url = data.url.clone();
        dest.status_code = data.status_code;
        dest.status_message = data.status_message.clone();
        dest.headers = data.headers.clone();
        dest.fetch_null_body = data.fetch_null_body;
        dest.body = data.body.clone();
    }));
    copy
}

pub fn fetch_take_buffered_body(source: &JsHttpRequest) -> Option<JsBytes<u8>> {
    if fetch_body_is_null(source) { return None; }
    fetch_check_buffered_body(source);
    // Moving a Request body locks the original stream, including references
    // obtained before the move. A null body remains reusable.
    let stream = fetch_response_body_stream(source)?;
    let _ = web_stream_get_reader(&stream);
    stream.with_mut(|data| data.disturbed = true);
    Some(source.with_mut(|data| {
        data.fetch_body_used = true;
        bytes_from_vec(std::mem::take(&mut data.body))
    }))
}

pub fn fetch_start(
    url: &JsString,
    method: &JsString,
    headers: &JsArray<JsString>,
    body: Option<&JsBytes<u8>>,
) -> JsPromise<JsHttpRequest> {
    let result = promise_new();
    let setup_guard = result.clone();
    let setup_target = result.clone();
    let url = url.clone();
    let method = method.clone();
    let headers = headers.clone();
    let body = body.cloned();
    promise_run_segment(&setup_guard, move || {
        let (host, port, path) = http_client_url_parts(&url, false);
        let request = http_client_new(
            &host,
            port,
            &path,
            &method,
            false,
            0.0,
            &headers,
            false,
            true,
            &empty_string(),
            None,
        );

        let fulfilled = setup_target.clone();
        let fulfilled_trace = setup_target.clone();
        let response_url = url.clone();
        http_client_on_response(
            &request,
            Rc::new(move |response| {
                http_request_mark_fetch_response(&response, &response_url);
                // Every native HTTP response owns one stable body stream.
                // text()/arrayBuffer() and Response.body therefore share
                // disturbance, locking and object identity.
                let _ = fetch_response_body_stream(&response);
                let _ = promise_fulfill(&fulfilled, response);
            }),
            Rc::new(move |tracer| tracer.edge(&fulfilled_trace)),
            true,
        );

        let rejected = setup_target.clone();
        let rejected_trace = setup_target.clone();
        http_client_on_error(
            &request,
            Rc::new(move |error| {
                let _ = promise_reject(&rejected, caught_value(error));
            }),
            Rc::new(move |tracer| tracer.edge(&rejected_trace)),
            true,
        );
        if let Some(body) = body {
            http_client_write_bytes(&request, &body);
        }
        http_client_end(&request);
    });
    result
}

pub fn fetch_response_bytes(response: &JsHttpRequest) -> JsPromise<JsBytes<u8>> {
    if fetch_body_is_null(response) { return promise_resolved(bytes_from_vec(Vec::new())); }
    if let Some(body) = response.with(|r| r.fetch_stream_body.clone()) { return body.consume(); }
    if !http_request_claim_fetch_body(response) {
        return promise_rejected(caught_value(error_new(
            "TypeError",
            string("Body is unusable: Body has already been read"),
        )));
    }
    let result = promise_new();
    if response.with(|response| response.ended) {
        let _ = promise_fulfill(&result, bytes_from_elements(Vec::new()));
        return result;
    }

    let body = Rc::new(RefCell::new(Vec::new()));
    let body_at_end = body.clone();
    let fulfilled = result.clone();
    let fulfilled_trace = result.clone();
    http_request_on_end(
        response,
        Rc::new(move || {
            let bytes = bytes_from_elements(std::mem::take(&mut *body_at_end.borrow_mut()));
            let _ = promise_fulfill(&fulfilled, bytes);
        }),
        Rc::new(move |tracer| tracer.edge(&fulfilled_trace)),
        true,
    );

    http_request_on_data(
        response,
        Rc::new(move |chunk, _encoding_utf8| body.borrow_mut().extend(bytes_u8_values(&chunk))),
        Rc::new(|_| {}),
        false,
    );
    http_request_resume(response);
    result
}

pub fn fetch_response_text(response: &JsHttpRequest) -> JsPromise<JsString> {
    let bytes = fetch_response_bytes(response);
    promise_map(&bytes, |bytes| {
        let values = bytes_u8_values(&bytes);
        let values = values.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&values);
        string(&String::from_utf8_lossy(values))
    })
}

pub fn fetch_response_header(response: &JsHttpRequest, name: &JsString) -> Option<JsString> {
    let lower = name.to_ascii_lowercase();
    http_request_headers(response)
        .into_iter()
        .find(|(header, _)| header == lower)
        .map(|(_, value)| value)
}

pub fn fetch_response_set_cookies(response: &JsHttpRequest) -> Vec<JsString> {
    http_request_headers(response)
        .into_iter()
        .filter_map(|(name, value)| (name.as_ref() == "set-cookie").then_some(value))
        .collect()
}
