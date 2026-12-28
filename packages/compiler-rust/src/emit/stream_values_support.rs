struct NativeStreamPipelineFrame {
    reader: Option<runtime::JsWebReader<runtime::JsBytes<u8>>>,
    destination: Option<NativeValue>,
}

impl runtime::Trace for NativeStreamPipelineFrame {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        if let Some(reader) = &self.reader {
            tracer.edge(reader);
        }
        if let Some(destination) = &self.destination {
            destination.trace_native(tracer);
        }
    }
}

impl runtime::ClearEdges for NativeStreamPipelineFrame {
    fn clear_edges(&mut self) {
        self.reader = None;
        self.destination = None;
    }
}

fn native_pipe_transform(stream: &runtime::JsWebStream<runtime::JsBytes<u8>>, transform: NativeValue) -> NativeValue {
    let readable = native_value_get(transform.clone(), runtime::string("readable"));
    let writable = native_value_get(transform, runtime::string("writable"));
    let get_writer = native_value_get(writable.clone(), runtime::string("getWriter"));
    let writer = native_value_call_with_this(get_writer, writable, vec![], "getWriter");
    let frame = runtime::Gc::new(NativeStreamPipelineFrame {
        reader: Some(runtime::web_stream_get_reader(stream)),
        destination: Some(writer),
    });
    native_stream_pipeline_read(frame);
    readable
}

fn native_stream_pipeline_finish(
    frame: runtime::Gc<NativeStreamPipelineFrame>,
    failure: Option<runtime::Caught>,
) {
    let (reader, writer) = frame.with_mut(|state| (state.reader.take(), state.destination.take()));
    if let Some(reader) = reader {
        runtime::web_reader_release(&reader);
    }
    if let Some(writer) = writer {
        let (method, args) = match failure {
            Some(reason) => ("abort", vec![native_caught(reason)]),
            None => ("close", vec![]),
        };
        let callback = native_value_get(writer.clone(), runtime::string(method));
        native_value_call_with_this(callback, writer, args, method);
    }
}

fn native_stream_pipeline_written(
    frame: runtime::Gc<NativeStreamPipelineFrame>,
    outcome: Result<NativeValue, runtime::Caught>,
) {
    match outcome {
        Ok(_) => native_stream_pipeline_read(frame),
        Err(reason) => native_stream_pipeline_finish(frame, Some(reason)),
    }
}

fn native_stream_pipeline_chunk(
    frame: runtime::Gc<NativeStreamPipelineFrame>,
    outcome: Result<Option<runtime::JsBytes<u8>>, runtime::Caught>,
) {
    let chunk = match outcome {
        Ok(Some(chunk)) => chunk,
        Ok(None) => {
            native_stream_pipeline_finish(frame, None);
            return;
        }
        Err(reason) => {
            native_stream_pipeline_finish(frame, Some(reason));
            return;
        }
    };
    let destination = frame.with(|state| {
        state
            .destination
            .as_ref()
            .expect("js-rust: cleared stream.pipeline destination")
            .clone()
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let write = native_value_get(destination.clone(), runtime::string("write"));
        native_value_call_with_this(write, destination, vec![native_box_web_bytes(chunk)], "write")
    }));
    match result {
        Ok(NativeValue::Promise(promise)) => {
            runtime::promise_then_traced(&promise, frame, native_stream_pipeline_written)
        }
        Ok(_) => native_stream_pipeline_read(frame),
        Err(payload) => native_stream_pipeline_finish(frame, Some(runtime::caught_from_panic(payload))),
    }
}

fn native_stream_pipeline_read(frame: runtime::Gc<NativeStreamPipelineFrame>) {
    let reader = frame.with(|state| {
        state
            .reader
            .as_ref()
            .expect("js-rust: cleared stream.pipeline reader")
            .clone()
    });
    let next = runtime::web_reader_read(&reader);
    runtime::promise_then_traced(&next, frame, native_stream_pipeline_chunk);
}

// `stream.finished` calls back once, with this = stream. A WHATWG stream
// (Node's eosWeb) reports on the nextTick queue after the closed promise's
// reaction, and the returned cleanup function is a no-op, as in Node.
fn native_stream_finished(args: Vec<NativeValue>) -> NativeValue {
    let mut args = args.into_iter();
    let count = args.len();
    let mut next = || args.next().unwrap_or(NativeValue::Undefined);
    let stream = next();
    let (options, callback) = if count == 2 { (NativeValue::Undefined, next()) } else { (next(), next()) };
    // validateObject: `typeof options === 'object'` (functions and primitives fail).
    if ["function", "number", "string", "boolean", "bigint", "symbol"]
        .iter()
        .any(|kind| native_value_test(&options, kind))
    {
        runtime::throw_type_error_code(
            format!(
                "The \"options\" argument must be of type object. Received {}",
                native_util_inherits_received(&options)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    if !native_value_is_function(&callback) {
        runtime::throw_type_error_code(
            format!(
                "The \"callback\" argument must be of type function. Received {}",
                native_util_inherits_received(&callback)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    if native_value_has_stream_state(&stream) {
        return native_node_stream_finished(&stream, &options, callback);
    }
    let NativeValue::WebBytesStream(web) = &stream else {
        native_stream_expected(&stream);
    };
    if !matches!(options, NativeValue::Null | NativeValue::Undefined)
        && !matches!(
            native_value_get(options.clone(), runtime::string("signal")),
            NativeValue::Undefined
        )
    {
        runtime::throw_error_code(
            "js-rust: stream.finished options.signal is not ported for a ReadableStream".to_owned(),
            "JSR1031",
        );
    }
    let closed = runtime::web_stream_closed(web);
    runtime::promise_then(
        &closed,
        Box::new(move |outcome| {
            let argument = match outcome {
                Ok(()) => NativeValue::Undefined,
                Err(error) => native_caught(error),
            };
            // eosWeb's resolver defers the callback to the nextTick queue.
            runtime::process_next_tick(Box::new(move || {
                let _ = native_value_call_with_this(callback, stream, vec![argument], "finished callback");
            }));
        }),
    );
    // eosWeb returns its shared no-op.
    NativeValue::Host("internal/streams", "nop")
}
/// Refuses a value that is no stream; an object with the methods of one is a
/// stream to Node.
fn native_stream_expected(value: &NativeValue) -> ! {
    let object = native_value_test(value, "truthy") && !native_promise_primitive(value);
    let has = |name: &str| native_value_is_function(&native_value_get(value.clone(), runtime::string(name)));
    if object && (has("on") && (has("write") || has("pipe")) || has("getWriter")) {
        runtime::throw_error_code(
            "js-rust: watching a stream that is not a native Node stream or a byte ReadableStream is not ported".into(),
            "JSR1031",
        );
    }
    runtime::throw_type_error_code(
        format!(
            "The \"stream\" argument must be an instance of ReadableStream, WritableStream, or Stream. Received {}",
            native_util_inherits_received(value)
        ),
        "ERR_INVALID_ARG_TYPE",
    )
}
