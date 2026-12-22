struct NativeStreamPipelineFrame {
    reader: Option<runtime::JsWebReader<runtime::JsBytes<u8>>>,
    destination: Option<NativeValue>,
    callback: Option<NativeValue>,
}

impl runtime::Trace for NativeStreamPipelineFrame {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        if let Some(reader) = &self.reader {
            tracer.edge(reader);
        }
        if let Some(destination) = &self.destination {
            destination.trace_native(tracer);
        }
        if let Some(callback) = &self.callback {
            callback.trace_native(tracer);
        }
    }
}

impl runtime::ClearEdges for NativeStreamPipelineFrame {
    fn clear_edges(&mut self) {
        self.reader = None;
        self.destination = None;
        self.callback = None;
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
        callback: None,
    });
    native_stream_pipeline_read(frame);
    readable
}

fn native_stream_pipeline_finish(
    frame: runtime::Gc<NativeStreamPipelineFrame>,
    failure: Option<runtime::Caught>,
) {
    if frame.with(|state| state.callback.is_none()) {
        let (reader, writer) = frame.with_mut(|state| (state.reader.take(), state.destination.take()));
        if let Some(reader) = reader { runtime::web_reader_release(&reader); }
        if let Some(writer) = writer {
            let (method, args) = match failure {
                Some(reason) => ("abort", vec![native_caught(reason)]),
                None => ("close", vec![]),
            };
            let callback = native_value_get(writer.clone(), runtime::string(method));
            native_value_call_with_this(callback, writer, args, method);
        }
        return;
    }
    let (reader, callback) = frame.with_mut(|state| {
        (
            state.reader.take(),
            state.callback.take().unwrap_or(NativeValue::Undefined),
        )
    });
    if let Some(reader) = reader {
        runtime::web_reader_release(&reader);
    }
    frame.with_mut(|state| state.destination = None);
    let argument = failure.map(native_caught).unwrap_or(NativeValue::Undefined);
    let _ = native_value_call(callback, vec![argument], "stream.pipeline callback");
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
    if frame.with(|state| state.callback.is_none()) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let write = native_value_get(destination.clone(), runtime::string("write"));
            native_value_call_with_this(write, destination, vec![native_box_web_bytes(chunk)], "write")
        }));
        match result {
            Ok(NativeValue::Promise(promise)) => runtime::promise_then_traced(&promise, frame, native_stream_pipeline_written),
            Ok(_) => native_stream_pipeline_read(frame),
            Err(payload) => native_stream_pipeline_finish(frame, Some(runtime::caught_from_panic(payload))),
        }
        return;
    }
    let completion = runtime::promise_new();
    let callback = NativeValue::PromisifyCallback(completion.clone());
    let transformed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let transform = native_value_get(destination.clone(), runtime::string("_transform"));
        native_value_call_with_this(
            transform,
            destination,
            vec![
                native_box_web_bytes(chunk),
                NativeValue::String(runtime::string("buffer")),
                callback,
            ],
            "stream.pipeline _transform",
        )
    }));
    if let Err(payload) = transformed {
        native_stream_pipeline_finish(frame, Some(runtime::caught_from_panic(payload)));
        return;
    }
    runtime::promise_then_traced(&completion, frame, native_stream_pipeline_written);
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

fn native_stream_pipeline(
    source: NativeValue,
    destination: NativeValue,
    callback: NativeValue,
) -> NativeValue {
    if !native_value_is_function(&callback) {
        runtime::throw_type_error("stream.pipeline callback must be a function".into());
    }
    let NativeValue::WebBytesStream(stream) = source else {
        runtime::throw_type_error(
            "stream.pipeline source must be a native byte ReadableStream".into(),
        );
    };
    let reader = runtime::web_stream_get_reader(&stream);
    let result = destination.clone();
    let frame = runtime::Gc::new(NativeStreamPipelineFrame {
        reader: Some(reader),
        destination: Some(destination),
        callback: Some(callback),
    });
    native_stream_pipeline_read(frame);
    result
}

// `stream.finished(stream, callback)` for a WHATWG stream (Node's eosWeb):
// the callback runs once, on the nextTick queue after the closed promise's
// reaction, with this =
// stream, receiving undefined after close/cancel or the stream's error. The
// returned cleanup function is a no-op, as in Node.
fn native_stream_finished(stream: NativeValue, callback: NativeValue) -> NativeValue {
    if !native_value_is_function(&callback) {
        runtime::throw_type_error_code(
            format!(
                "The \"callback\" argument must be of type function. Received {}",
                native_util_inherits_received(&callback)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    let NativeValue::WebBytesStream(web) = &stream else {
        runtime::throw_error_code(
            "js-rust: stream.finished is ported for WHATWG ReadableStreams only".to_owned(),
            "JSR1031",
        );
    };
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
    NativeValue::StringMethod(28)
}

// `stream.finished(stream, options, callback)`: Node validates the options
// object first. WHATWG streams honour only `signal`, whose abort wiring is not
// ported, so a signal throws JSR1031; the remaining options do not apply.
fn native_stream_finished_options(stream: NativeValue, options: NativeValue, callback: NativeValue) -> NativeValue {
    if matches!(options, NativeValue::Null | NativeValue::Undefined) {
        return native_stream_finished(stream, callback);
    }
    // validateObject: `typeof options === 'object'` (functions and primitives fail).
    let object = !["function", "number", "string", "boolean", "bigint", "symbol"]
        .iter()
        .any(|kind| native_value_test(&options, kind));
    if !object {
        runtime::throw_type_error_code(
            format!(
                "The \"options\" argument must be of type object. Received {}",
                native_util_inherits_received(&options)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    if matches!(&stream, NativeValue::WebBytesStream(_))
        && !matches!(
            native_value_get(options.clone(), runtime::string("signal")),
            NativeValue::Undefined
        )
    {
        runtime::throw_error_code(
            "js-rust: stream.finished options.signal is not ported".to_owned(),
            "JSR1031",
        );
    }
    native_stream_finished(stream, callback)
}
