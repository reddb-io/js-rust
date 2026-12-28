// `stream.pipeline`, and reading a whole stream (`stream/consumers`).

type NodePipelineRef = runtime::Gc<NodePipeline>;
struct NodePipeline {
    callback: NativeValue,
    error: NativeValue,
    value: NativeValue,
    /// How many ends a success still waits for.
    open: i32,
    /// The streams to destroy, unless their flag says that they have ended.
    streams: std::collections::VecDeque<(NativeValue, std::rc::Rc<std::cell::Cell<bool>>)>,
    /// What stops watching a last stream that can still be read.
    cleanups: Vec<NativeValue>,
    controller: runtime::JsAbortSignal<NativeValue>,
    signal: NativeValue,
}
impl runtime::Trace for NodePipeline {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        for value in [&self.callback, &self.error, &self.value, &self.signal] {
            value.trace_native(tracer);
        }
        for (stream, _) in &self.streams {
            stream.trace_native(tracer);
        }
        for cleanup in &self.cleanups {
            cleanup.trace_native(tracer);
        }
        tracer.edge(&self.controller);
    }
}
impl runtime::ClearEdges for NodePipeline {
    fn clear_edges(&mut self) {
        for value in [&mut self.callback, &mut self.error, &mut self.value, &mut self.signal] {
            *value = NativeValue::Undefined;
        }
        self.streams.clear();
        self.cleanups.clear();
    }
}

fn node_pipeline_finish(pipeline: &NodePipelineRef, error: NativeValue) {
    let last = pipeline.with_mut(|pipeline| {
        pipeline.open -= 1;
        pipeline.open == 0
    });
    node_pipeline_settle(pipeline, error, last);
}
fn node_pipeline_settle(pipeline: &NodePipelineRef, error: NativeValue, last: bool) {
    let mut current = pipeline.with(|pipeline| pipeline.error.clone());
    let text = |error: &NativeValue, name: &str, expected: &str| {
        matches!(native_value_get(error.clone(), runtime::string(name)), NativeValue::String(text) if text == expected)
    };
    if node_stream_truthy(&error)
        && (!node_stream_truthy(&current)
            || text(&current, "code", "ERR_STREAM_PREMATURE_CLOSE")
            || text(&current, "name", "AbortError"))
    {
        pipeline.with_mut(|pipeline| pipeline.error = error.clone());
        current = error;
    }
    let failed = node_stream_truthy(&current);
    if !failed && !last {
        return;
    }
    while let Some((stream, ended)) = pipeline.with_mut(|pipeline| pipeline.streams.pop_front()) {
        if !ended.replace(true) {
            let error = if failed {
                current.clone()
            } else {
                node_stream_error("Error", "Cannot call pipe after a stream was destroyed", "ERR_STREAM_DESTROYED")
            };
            node_stream_destroyer(&stream, error);
        }
    }
    let (signal, controller) = pipeline.with(|pipeline| (pipeline.signal.clone(), pipeline.controller.clone()));
    if let NativeValue::AbortSignal(signal) = signal {
        runtime::abort_signal_remove_listener(&signal, pipeline.identity());
    }
    if !runtime::abort_signal_aborted(&controller) {
        let reason = node_stream_error("AbortError", "This operation was aborted", "ABORT_ERR");
        runtime::abort_controller_abort(&controller, reason);
    }
    if !last {
        return;
    }
    if !failed {
        for cleanup in pipeline.with_mut(|pipeline| std::mem::take(&mut pipeline.cleanups)) {
            node_stream_call(&cleanup, Vec::new());
        }
    }
    let (callback, value) = pipeline.with_mut(|pipeline| {
        pipeline.cleanups.clear();
        (
            std::mem::replace(&mut pipeline.callback, NativeValue::Undefined),
            std::mem::replace(&mut pipeline.value, NativeValue::Undefined),
        )
    });
    if !matches!(callback, NativeValue::Undefined) {
        node_stream_tick(move || node_stream_call(&callback, vec![current, value]));
    }
}
fn node_pipeline_function(
    pipeline: &NodePipelineRef,
    run: impl Fn(&NodePipelineRef, NativeValue) + 'static,
) -> NativeValue {
    node_stream_cell_function(pipeline, move |pipeline, args| {
        run(pipeline, node_stream_argument(&args, 0));
        NativeValue::Undefined
    })
}

/// Node's `isNodeStream`: a stream of its own or an object that looks like one.
fn node_stream_like(value: &NativeValue) -> bool {
    node_stream_state(value).is_some()
        || node_stream_truthy(value)
            && !native_promise_primitive(value)
            && node_stream_has(value, "on")
            && (node_stream_has(value, "write") || node_stream_has(value, "pipe"))
}
/// The iterator of an iterable value and whether it is an asynchronous one.
fn node_stream_iterable(value: &NativeValue, asynchronous: bool) -> Option<(NativeValue, bool)> {
    if matches!(value, NativeValue::Undefined | NativeValue::Null | NativeValue::WebBytesStream(_))
        || native_value_is_number(value)
    {
        return None;
    }
    [
        (runtime::WellKnownSymbol::AsyncIterator, true),
        (runtime::WellKnownSymbol::Iterator, false),
    ]
    .into_iter()
    .take(if asynchronous { 1 } else { 2 })
    .find_map(|(symbol, asynchronous)| {
        let method = native_value_symbol_get(value.clone(), runtime::symbol_well_known(symbol));
        native_value_is_function(&method).then_some((method, asynchronous))
    })
}
fn node_stream_is_readable(stream: &NativeValue) -> bool {
    matches!(native_stream_query("isReadable", stream), NativeValue::Boolean(true))
}
fn node_pipeline_returned(expected: &str, name: &str, value: &NativeValue) -> ! {
    runtime::throw_type_error_code(
        format!(
            "Expected {expected} to be returned from the \"{name}\" function but got {}.",
            native_util_inherits_received(value)
        ),
        "ERR_INVALID_RETURN_VALUE",
    )
}

/// `end` closes the last stream, `signal` aborts the pipeline.
fn node_pipeline(
    mut streams: Vec<NativeValue>,
    callback: NativeValue,
    signal: NativeValue,
    end_last: bool,
) -> NativeValue {
    if let [NativeValue::Array(list)] = streams.as_slice() {
        streams = runtime::array_values(list);
    }
    if streams.len() < 2 {
        runtime::throw_type_error_code("The \"streams\" argument must be specified".into(), "ERR_MISSING_ARGS");
    }
    let controller = runtime::abort_controller_new::<NativeValue>();
    let pipeline = runtime::Gc::new(NodePipeline {
        callback,
        error: NativeValue::Undefined,
        value: NativeValue::Undefined,
        open: 0,
        streams: Default::default(),
        cleanups: Vec::new(),
        controller: controller.clone(),
        signal: signal.clone(),
    });
    if let NativeValue::AbortSignal(signal) = &signal {
        let (own, weak, traced) = (pipeline.downgrade(), signal.downgrade(), pipeline.clone());
        let abort = std::rc::Rc::new(move || {
            let (Some(pipeline), Some(signal)) = (own.upgrade(), weak.upgrade()) else { return };
            let reason = runtime::abort_signal_reason(&signal).unwrap_or(NativeValue::Undefined);
            node_pipeline_settle(&pipeline, node_stream_abort_error(reason), false);
        });
        if runtime::abort_signal_aborted(signal) {
            node_stream_tick(move || {
                let _alive = traced;
                abort();
            });
        } else {
            runtime::abort_signal_add_listener(
                signal,
                pipeline.identity(),
                std::rc::Rc::new(move |_| abort()),
                std::rc::Rc::new(move |tracer| tracer.edge(&traced)),
            );
        }
    } else if !matches!(signal, NativeValue::Undefined) {
        runtime::throw_type_error_code(
            format!(
                "The \"options.signal\" property must be an instance of AbortSignal. Received {}",
                native_util_inherits_received(&signal)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    let stage = || {
        native_ordinary_object_construct(Vec::new())
            .clone_with([("signal", NativeValue::AbortSignal(controller.clone()))])
    };
    let call = |function: &NativeValue, args| native_value_call(function.clone(), args, "pipeline stage");
    let mut result = NativeValue::Undefined;
    let count = streams.len();
    for (index, stream) in streams.iter().enumerate() {
        let (reading, writing) = (index + 1 < count, index > 0);
        let end = reading || end_last;
        let is_stream = node_stream_like(stream);
        if is_stream {
            if let Some(next) = streams.get(index + 1)
                && node_stream_truthy(next)
                && ["closed", "destroyed"].iter().any(|name| node_stream_truthy(&node_stream_member(next, name)))
            {
                runtime::throw_value(node_stream_error(
                    "Error",
                    "Cannot pipe to a closed or destroyed stream",
                    "ERR_STREAM_UNABLE_TO_PIPE",
                ));
            }
            let kept = !reading && node_stream_is_readable(stream);
            if end {
                let cleanup = node_pipeline_watch(&pipeline, stream, reading, writing);
                if kept {
                    pipeline.with_mut(|pipeline| pipeline.cleanups.push(cleanup));
                }
            }
            // Errors after the copy has completed still fail the pipeline.
            let failed = node_pipeline_function(&pipeline, |pipeline, error| {
                let named = |name: &str, expected: &str| {
                    matches!(native_value_get(error.clone(), runtime::string(name)), NativeValue::String(text) if text == expected)
                };
                if node_stream_truthy(&error)
                    && !named("name", "AbortError")
                    && !named("code", "ERR_STREAM_PREMATURE_CLOSE")
                {
                    node_pipeline_settle(pipeline, error.clone(), false);
                }
            });
            NodePipe::send(stream, "on", "error", failed.clone());
            if kept {
                let own = stream.clone();
                let cleanup = node_stream_function(vec![stream.clone(), failed.clone()], move |_| {
                    NodePipe::send(&own, "removeListener", "error", failed.clone());
                    NativeValue::Undefined
                });
                pipeline.with_mut(|pipeline| pipeline.cleanups.push(cleanup));
            }
        }
        if index == 0 {
            result = if native_value_is_function(stream) {
                let source = call(stream, vec![stage()]);
                if node_stream_iterable(&source, false).is_none() {
                    node_pipeline_returned("Iterable, AsyncIterable or Stream", "source", &source);
                }
                source
            } else {
                if node_stream_iterable(stream, false).is_none()
                    && !is_stream
                    && !matches!(stream, NativeValue::WebBytesStream(_))
                {
                    node_stream_invalid_body(stream);
                }
                stream.clone()
            };
        } else if native_value_is_function(stream) {
            result = call(stream, vec![result, stage()]);
            if reading {
                if node_stream_iterable(&result, true).is_none() {
                    node_pipeline_returned("AsyncIterable", &format!("transform[{}]", index - 1), &result);
                }
            } else {
                result = node_pipeline_proxy(&pipeline, result, end);
            }
        } else if is_stream {
            if node_stream_state(&result).is_some() {
                node_pipeline_pipe(&pipeline, &result, stream, end, !reading);
            } else if let Some(source) = NodePumpSource::of(&result) {
                pipeline.with_mut(|pipeline| pipeline.open += 1);
                node_pump(&pipeline, source, stream, end);
            } else {
                runtime::throw_type_error_code(
                    format!(
                        "The \"val\" argument must be an instance of Readable, Iterable, AsyncIterable, ReadableStream, or TransformStream. Received {}",
                        native_util_inherits_received(&result)
                    ),
                    "ERR_INVALID_ARG_TYPE",
                );
            }
            result = stream.clone();
        } else {
            node_stream_invalid_body(stream);
        }
    }
    result
}
/// What `Duplex.from` accepts besides streams and iterables is not ported.
fn node_stream_invalid_body(value: &NativeValue) -> ! {
    let accepted = matches!(value, NativeValue::Promise(_) | NativeValue::WebBytesStream(_))
        || node_stream_truthy(value)
            && !native_promise_primitive(value)
            && ["readable", "writable", "getWriter", "then", "arrayBuffer"]
                .iter()
                .any(|name| node_stream_truthy(&native_value_get(value.clone(), runtime::string(name))));
    if accepted {
        node_stream_unported("stream.pipeline over this kind of value");
    }
    runtime::throw_type_error_code(
        format!(
            "The \"body\" argument must be of type function or an instance of Blob, ReadableStream, WritableStream, Stream, Iterable, AsyncIterable, or Promise or {{ readable, writable }} pair. Received {}",
            native_util_inherits_received(value)
        ),
        "ERR_INVALID_ARG_TYPE",
    )
}
/// Destroys a stream when the pipeline fails before the stream has ended.
fn node_pipeline_watch(pipeline: &NodePipelineRef, stream: &NativeValue, reading: bool, writing: bool) -> NativeValue {
    let ended = std::rc::Rc::new(std::cell::Cell::new(false));
    let closed = ended.clone();
    NodePipe::send(stream, "on", "close", node_stream_function(Vec::new(), move |_| {
        closed.set(true);
        NativeValue::Undefined
    }));
    let options = native_ordinary_object_construct(Vec::new()).clone_with([
        ("readable", NativeValue::Boolean(reading)),
        ("writable", NativeValue::Boolean(writing)),
    ]);
    let reported = ended.clone();
    let callback = node_stream_function(Vec::new(), move |args| {
        reported.set(!node_stream_truthy(&node_stream_argument(&args, 0)));
        NativeValue::Undefined
    });
    let cleanup = native_node_stream_finished(stream, &options, callback);
    pipeline.with_mut(|pipeline| pipeline.streams.push_back((stream.clone(), ended)));
    cleanup
}
/// The stream that stands for what a last function returned.
fn node_pipeline_proxy(pipeline: &NodePipelineRef, returned: NativeValue, end: bool) -> NativeValue {
    let options = native_ordinary_object_construct(Vec::new())
        .clone_with([("objectMode", NativeValue::Boolean(true))]);
    let proxy = node_stream_new("PassThrough", vec![options]);
    let then = if node_stream_truthy(&returned) && !native_promise_primitive(&returned) {
        native_value_get(returned.clone(), runtime::string("then"))
    } else {
        NativeValue::Undefined
    };
    if native_value_is_function(&then) {
        pipeline.with_mut(|pipeline| pipeline.open += 1);
        let settled = |run: fn(&NodePipelineRef, &NativeValue, NativeValue, bool)| {
            let (own, traced, stream) = (pipeline.clone(), pipeline.clone(), proxy.clone());
            node_stream_traced_function(
                vec![proxy.clone()],
                std::rc::Rc::new(move |tracer| {
                    tracer.edge(&traced);
                    tracer.edge(&traced);
                }),
                move |args| {
                    run(&own, &stream, node_stream_argument(&args, 0), end);
                    NativeValue::Undefined
                },
            )
        };
        let fulfilled = settled(|pipeline, proxy, value, end| {
            pipeline.with_mut(|pipeline| pipeline.value = value.clone());
            if !matches!(value, NativeValue::Undefined | NativeValue::Null) {
                node_stream_send(proxy, "write", vec![value]);
            }
            if end {
                node_stream_send(proxy, "end", Vec::new());
            }
            let pipeline = pipeline.clone();
            node_stream_tick(move || node_pipeline_finish(&pipeline, NativeValue::Undefined));
        });
        let rejected = settled(|pipeline, proxy, error, _| {
            node_stream_send(proxy, "destroy", vec![error.clone()]);
            let pipeline = pipeline.clone();
            node_stream_tick(move || node_pipeline_finish(&pipeline, error));
        });
        native_value_call_with_this(then, returned, vec![fulfilled, rejected], "then");
    } else if let Some(source) = NodePumpSource::of(&returned)
        && !matches!(source, NodePumpSource::Iterator(_, true))
    {
        pipeline.with_mut(|pipeline| pipeline.open += 1);
        node_pump(pipeline, source, &proxy, end);
    } else {
        node_pipeline_returned("AsyncIterable or Promise", "destination", &returned);
    }
    let cleanup = node_pipeline_watch(pipeline, &proxy, false, true);
    pipeline.with_mut(|pipeline| pipeline.cleanups.push(cleanup));
    proxy
}
/// Pipes one stream into the next and waits for both of them.
fn node_pipeline_pipe(pipeline: &NodePipelineRef, source: &NativeValue, target: &NativeValue, end: bool, last: bool) {
    pipeline.with_mut(|pipeline| pipeline.open += 2);
    let ended = std::rc::Rc::new(std::cell::Cell::new(false));
    let before = ended.clone();
    NodePipe::send(target, "on", "close", node_pipeline_function(pipeline, move |pipeline, _| {
        if !before.get() {
            let error = node_stream_error("Error", "Premature close", "ERR_STREAM_PREMATURE_CLOSE");
            node_pipeline_settle(pipeline, error, false);
        }
    }));
    let options = native_ordinary_object_construct(Vec::new())
        .clone_with([("end", NativeValue::Boolean(false))]);
    node_stream_send(source, "pipe", vec![target.clone(), options]);
    if end {
        let own = target.clone();
        let finish = node_stream_function(vec![target.clone()], move |_| {
            ended.set(true);
            node_stream_send(&own, "end", Vec::new());
            NativeValue::Undefined
        });
        let state = node_stream_state(source).expect("a stream to read");
        if NodeStreamSides::of(&state).readable_finished {
            node_stream_tick(move || node_stream_call(&finish, Vec::new()));
        } else {
            NodePipe::send(source, "once", "end", finish);
        }
    } else {
        node_pipeline_finish(pipeline, NativeValue::Undefined);
    }
    let sides = |readable: bool| {
        native_ordinary_object_construct(Vec::new()).clone_with([
            ("readable", NativeValue::Boolean(readable)),
            ("writable", NativeValue::Boolean(!readable)),
        ])
    };
    let finish = node_pipeline_function(pipeline, |pipeline, error| node_pipeline_finish(pipeline, error));
    let (own, done) = (source.clone(), finish.clone());
    let traced = pipeline.clone();
    let pipeline_ref = pipeline.clone();
    let read = node_stream_traced_function(
        vec![source.clone(), finish.clone()],
        std::rc::Rc::new(move |tracer| {
            tracer.edge(&traced);
            tracer.edge(&traced);
        }),
        move |args| {
            let error = node_stream_argument(&args, 0);
            let early = node_stream_truthy(&error)
                && matches!(
                    native_value_get(error.clone(), runtime::string("code")),
                    NativeValue::String(code) if code == "ERR_STREAM_PREMATURE_CLOSE"
                );
            // A stream may close before it reports its end.
            let pending = early
                && node_stream_state(&own).is_some_and(|state| {
                    state.with(|state| {
                        state.readable.as_ref().is_some_and(|readable| {
                            readable.side.ended && readable.side.errored.is_none() && !readable.side.error_emitted
                        })
                    })
                });
            if pending {
                NodePipe::send(&own, "once", "end", done.clone());
                NodePipe::send(&own, "once", "error", done.clone());
            } else {
                node_pipeline_finish(&pipeline_ref, error);
            }
            NativeValue::Undefined
        },
    );
    native_node_stream_finished(source, &sides(true), read);
    let cleanup = native_node_stream_finished(target, &sides(false), finish);
    if last && node_stream_is_readable(target) {
        pipeline.with_mut(|pipeline| pipeline.cleanups.push(cleanup));
    }
}

/// What feeds a stream that is not another stream.
#[derive(Clone)]
enum NodePumpSource {
    /// An iterator and whether it is a synchronous one.
    Iterator(NativeValue, bool),
    Reader(runtime::JsWebReader<runtime::JsBytes<u8>>),
}
impl NodePumpSource {
    fn of(value: &NativeValue) -> Option<Self> {
        if let NativeValue::WebBytesStream(stream) = value {
            return Some(Self::Reader(runtime::web_stream_get_reader(stream)));
        }
        let (method, asynchronous) = node_stream_iterable(value, false)?;
        let iterator = native_value_call_with_this(method, value.clone(), Vec::new(), "iterator");
        Some(Self::Iterator(iterator, !asynchronous))
    }
    /// `{ value, done }` of the next chunk.
    fn next(&self) -> runtime::JsPromise<NativeValue> {
        match self {
            Self::Iterator(iterator, synchronous) => native_async_iterator_next(iterator, *synchronous),
            Self::Reader(reader) => runtime::web_reader_read_with(reader, native_web_read_result),
        }
    }
    fn close(&self) -> runtime::JsPromise<NativeValue> {
        match self {
            Self::Iterator(iterator, synchronous) => native_async_iterator_close(iterator, *synchronous),
            Self::Reader(reader) => {
                runtime::web_reader_release(reader);
                runtime::promise_resolved(NativeValue::Undefined)
            }
        }
    }
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        match self {
            Self::Iterator(iterator, _) => iterator.trace_native(tracer),
            Self::Reader(reader) => tracer.edge(reader),
        }
    }
}
struct NodePump {
    pipeline: Option<NodePipelineRef>,
    source: Option<NodePumpSource>,
    target: NativeValue,
    end: bool,
    /// Every chunk was written and only the target has to finish.
    done: bool,
    error: NativeValue,
    waiting: Option<runtime::JsPromise<NativeValue>>,
    /// The drain listener and the function that stops watching the target.
    listeners: Vec<NativeValue>,
}
impl runtime::Trace for NodePump {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        if let Some(pipeline) = &self.pipeline {
            tracer.edge(pipeline);
        }
        if let Some(source) = &self.source {
            source.trace(tracer);
        }
        if let Some(waiting) = &self.waiting {
            tracer.edge(waiting);
        }
        self.target.trace_native(tracer);
        self.error.trace_native(tracer);
        for listener in &self.listeners {
            listener.trace_native(tracer);
        }
    }
}
impl runtime::ClearEdges for NodePump {
    fn clear_edges(&mut self) {
        self.pipeline = None;
        self.source = None;
        self.waiting = None;
        self.target = NativeValue::Undefined;
        self.error = NativeValue::Undefined;
        self.listeners.clear();
    }
}
type NodePumpRef = runtime::Gc<NodePump>;

fn node_pump(pipeline: &NodePipelineRef, source: NodePumpSource, target: &NativeValue, end: bool) {
    let pump = runtime::Gc::new(NodePump {
        pipeline: Some(pipeline.clone()),
        source: Some(source),
        target: target.clone(),
        end,
        done: false,
        error: NativeValue::Undefined,
        waiting: None,
        listeners: Vec::new(),
    });
    let resume = node_stream_cell_function(&pump, |pump, args| {
        let error = node_stream_argument(&args, 0);
        let waiting = pump.with_mut(|pump| {
            if node_stream_truthy(&error) {
                pump.error = error;
            }
            pump.waiting.take()
        });
        if let Some(waiting) = waiting {
            runtime::promise_fulfill(&waiting, NativeValue::Undefined);
        }
        NativeValue::Undefined
    });
    NodePipe::send(target, "on", "drain", resume.clone());
    let options = native_ordinary_object_construct(Vec::new())
        .clone_with([("readable", NativeValue::Boolean(false))]);
    let cleanup = native_node_stream_finished(target, &options, resume.clone());
    pump.with_mut(|pump| pump.listeners = vec![resume, cleanup]);
    node_pump_run(pump, false, |pump| {
        if node_stream_truthy(&node_stream_member(&pump.with(|pump| pump.target.clone()), "writableNeedDrain")) {
            node_pump_wait(pump);
        } else {
            node_pump_next(pump);
        }
    });
}
/// Runs a step; what it throws ends the copy. An exception of the loop's body
/// closes the source first.
fn node_pump_run(pump: NodePumpRef, body: bool, step: impl FnOnce(&NodePumpRef)) {
    let Err(error) = node_stream_caught(|| step(&pump)) else { return };
    let source = pump.with(|pump| pump.source.clone());
    match source.filter(|_| body) {
        None => node_pump_failed(&pump, error),
        Some(source) => {
            let closed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source.close()));
            match closed {
                Ok(closed) => runtime::promise_then(&closed, Box::new(move |_| node_pump_failed(&pump, error))),
                Err(_) => node_pump_failed(&pump, error),
            }
        }
    }
}
fn node_pump_next(pump: &NodePumpRef) {
    let source = pump.with(|pump| pump.source.clone()).expect("a pump that runs");
    runtime::promise_then_traced(&source.next(), pump.clone(), |pump, outcome| {
        let result = match outcome {
            Ok(result) => result,
            Err(reason) => return node_pump_failed(&pump, native_caught(reason)),
        };
        node_pump_run(pump, true, |pump| {
            let (value, done) = native_iterator_step(result);
            let (target, end) = pump.with(|pump| (pump.target.clone(), pump.end));
            if !done {
                if node_stream_truthy(&node_stream_send(&target, "write", vec![value])) {
                    node_pump_next(pump);
                } else {
                    node_pump_wait(pump);
                }
                return;
            }
            pump.with_mut(|pump| {
                pump.source = None;
                pump.done = true;
            });
            if end {
                node_stream_send(&target, "end", Vec::new());
                node_pump_wait(pump);
            } else {
                node_pump_ended(pump, NativeValue::Undefined);
            }
        });
    });
}
/// Goes on once the target has room or has finished.
fn node_pump_wait(pump: &NodePumpRef) {
    let waiting = runtime::promise_new::<NativeValue>();
    if pump.with(|pump| node_stream_truthy(&pump.error)) {
        runtime::promise_fulfill(&waiting, NativeValue::Undefined);
    } else {
        pump.with_mut(|pump| pump.waiting = Some(waiting.clone()));
    }
    runtime::promise_then_traced(&waiting, pump.clone(), |pump, _| {
        node_pump_run(pump, true, |pump| {
            let (error, done) = pump.with(|pump| (pump.error.clone(), pump.done));
            if node_stream_truthy(&error) {
                runtime::throw_value(error);
            }
            if done {
                node_pump_ended(pump, NativeValue::Undefined);
            } else {
                node_pump_next(pump);
            }
        });
    });
}
fn node_pump_failed(pump: &NodePumpRef, error: NativeValue) {
    let own = pump.with(|pump| pump.error.clone());
    let error = if native_value_eq(&own, &error) { error } else { node_stream_aggregate(own, error) };
    node_pump_ended(pump, error);
}
fn node_pump_ended(pump: &NodePumpRef, error: NativeValue) {
    let (pipeline, target, listeners) = pump.with_mut(|pump| {
        pump.source = None;
        (pump.pipeline.take(), pump.target.clone(), std::mem::take(&mut pump.listeners))
    });
    if let Some(pipeline) = pipeline {
        node_pipeline_finish(&pipeline, error);
    }
    if let [resume, cleanup] = listeners.as_slice() {
        node_stream_call(cleanup, Vec::new());
        NodePipe::send(&target, "off", "drain", resume.clone());
    }
}

/// Every chunk of a stream or iterable.
struct NodeStreamChunks {
    source: Option<NodePumpSource>,
    chunks: Vec<NativeValue>,
    result: Option<runtime::JsPromise<NativeValue>>,
    convert: fn(Vec<NativeValue>) -> NativeValue,
}
impl runtime::Trace for NodeStreamChunks {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        if let Some(source) = &self.source {
            source.trace(tracer);
        }
        if let Some(result) = &self.result {
            tracer.edge(result);
        }
        for chunk in &self.chunks {
            chunk.trace_native(tracer);
        }
    }
}
impl runtime::ClearEdges for NodeStreamChunks {
    fn clear_edges(&mut self) {
        self.source = None;
        self.result = None;
        self.chunks.clear();
    }
}
/// A promise of what `convert` makes of every chunk.
fn node_stream_consume(stream: &NativeValue, convert: fn(Vec<NativeValue>) -> NativeValue) -> NativeValue {
    let result = runtime::promise_new::<NativeValue>();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        NodePumpSource::of(stream).unwrap_or_else(|| {
            let received = match stream {
                NativeValue::Undefined | NativeValue::Null | NativeValue::Symbol(_) => native_value_inspect(stream.clone()),
                _ => "stream".into(),
            };
            runtime::throw_type_error(format!("{received} is not async iterable"))
        })
    })) {
        Err(payload) => {
            runtime::promise_reject(&result, runtime::caught_from_panic(payload));
        }
        Ok(source) => node_stream_consume_next(runtime::Gc::new(NodeStreamChunks {
            source: Some(source),
            chunks: Vec::new(),
            result: Some(result.clone()),
            convert,
        })),
    }
    NativeValue::Promise(result)
}
fn node_stream_consume_next(reader: runtime::Gc<NodeStreamChunks>) {
    let source = reader.with(|reader| reader.source.clone()).expect("a reader that runs");
    let step = |reader: runtime::Gc<NodeStreamChunks>, outcome: Result<NativeValue, runtime::Caught>| {
        let mut done = false;
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let result = outcome.unwrap_or_else(|reason| runtime::throw_value(native_caught(reason)));
            let (value, last) = native_iterator_step(result);
            if !last {
                reader.with_mut(|reader| reader.chunks.push(value));
                return NativeValue::Undefined;
            }
            done = true;
            let (chunks, convert) = reader.with_mut(|reader| (std::mem::take(&mut reader.chunks), reader.convert));
            convert(chunks)
        }));
        if read.is_ok() && !done {
            return node_stream_consume_next(reader);
        }
        let result = reader.with_mut(|reader| {
            reader.source = None;
            reader.result.take()
        });
        let result = result.expect("a reader that runs");
        match read {
            Ok(value) => runtime::promise_fulfill(&result, value),
            Err(payload) => runtime::promise_reject(&result, runtime::caught_from_panic(payload)),
        };
    };
    runtime::promise_then_traced(&source.next(), reader, step);
}
fn node_stream_chunks_text(chunks: Vec<NativeValue>) -> NativeValue {
    let decoder = runtime::text_decoder_new();
    let mut text = Vec::new();
    for chunk in chunks {
        text.push(match &chunk {
            NativeValue::String(chunk) => chunk.clone(),
            chunk => match native_value_bytes(chunk) {
                Some(bytes) => runtime::text_decode_stream(decoder, &bytes, true, false),
                None => runtime::throw_type_error_code(
                    format!(
                        "The \"list\" argument must be an instance of SharedArrayBuffer, ArrayBuffer or ArrayBufferView. Received {}",
                        native_util_inherits_received(chunk)
                    ),
                    "ERR_INVALID_ARG_TYPE",
                ),
            },
        });
    }
    text.push(runtime::text_decode_stream(decoder, &runtime::buffer_alloc(0.0), false, false));
    NativeValue::String(runtime::array_join(&runtime::array_new(text), &runtime::string("")))
}
fn node_stream_chunks_buffer(chunks: Vec<NativeValue>) -> NativeValue {
    let parts = chunks
        .iter()
        .map(|chunk| match native_value_bytes(chunk) {
            Some(bytes) => bytes,
            None => runtime::buffer_from_string(&native_value_string(chunk.clone()), &runtime::string("utf8")),
        })
        .collect::<Vec<_>>();
    native_box_web_bytes(runtime::buffer_concat(&runtime::array_new(parts)))
}
fn native_stream_consume(name: &str, stream: &NativeValue) -> NativeValue {
    let convert: fn(Vec<NativeValue>) -> NativeValue = match name {
        "text" => node_stream_chunks_text,
        "json" => |chunks| runtime::native_json_parse(vec![node_stream_chunks_text(chunks)]),
        "arrayBuffer" => |chunks| match native_value_bytes(&node_stream_chunks_buffer(chunks)) {
            Some(bytes) => NativeValue::ArrayBuffer(runtime::bytes_copy(&bytes)),
            None => unreachable!("joined bytes"),
        },
        "blob" => |chunks| native_blob_new(NativeValue::Array(runtime::array_new(chunks)), NativeValue::Undefined),
        _ => node_stream_chunks_buffer,
    };
    node_stream_consume(stream, convert)
}

// The functions of `stream` and `stream/promises`.

fn native_stream_pipeline(mut args: Vec<NativeValue>) -> NativeValue {
    let callback = args.pop().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {
        runtime::throw_type_error_code(
            format!(
                "The \"streams[stream.length - 1]\" property must be of type function. Received {}",
                native_util_inherits_received(&callback)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    node_pipeline(args, callback, NativeValue::Undefined, true)
}
fn native_stream_destroy(stream: &NativeValue, error: NativeValue) {
    if node_stream_truthy(stream) {
        node_stream_destroyer(stream, error);
    }
}
fn native_stream_add_abort_signal(signal: NativeValue, stream: NativeValue) -> NativeValue {
    if matches!(signal, NativeValue::AbortSignal(_)) && !node_stream_like(&stream) {
        native_stream_expected(&stream);
    }
    node_stream_add_abort_signal(&signal, &stream);
    stream
}
/// Settles `promise` with the outcome of `pipeline` or `finished`.
fn native_stream_promise(name: &str, mut args: Vec<NativeValue>, promise: runtime::JsPromise<NativeValue>) {
    let options = if name == "finished" {
        let options = node_stream_argument(&args, 1);
        args.truncate(1);
        options
    } else {
        match args.last() {
            Some(last)
                if node_stream_truthy(last)
                    && !native_promise_primitive(last)
                    && !native_value_is_function(last)
                    && !node_stream_like(last)
                    && !matches!(last, NativeValue::WebBytesStream(_))
                    && node_stream_iterable(last, false).is_none() =>
            {
                args.pop().expect("options")
            }
            _ => NativeValue::Undefined,
        }
    };
    let option = |name: &str| match &options {
        NativeValue::Undefined | NativeValue::Null => NativeValue::Undefined,
        options => native_value_get(options.clone(), runtime::string(name)),
    };
    let cleanup = std::rc::Rc::new(std::cell::RefCell::new(None::<NativeValue>));
    let stop = cleanup.clone();
    let callback = {
        let traced = promise.clone();
        let trace = std::rc::Rc::new(move |tracer: &mut runtime::Tracer<'_>| {
            tracer.edge(&traced);
            tracer.edge(&traced);
        });
        node_stream_traced_function(Vec::new(), trace, move |args| {
            if let Some(stop) = stop.borrow_mut().take() {
                node_stream_call(&stop, Vec::new());
            }
            let error = node_stream_argument(&args, 0);
            if node_stream_truthy(&error) {
                runtime::promise_reject(&promise, runtime::caught_value(error));
            } else {
                runtime::promise_fulfill(&promise, node_stream_argument(&args, 1));
            }
            NativeValue::Undefined
        })
    };
    if name == "finished" {
        let auto = node_stream_truthy(&option("cleanup"));
        let watched = native_stream_finished(vec![node_stream_argument(&args, 0), options.clone(), callback]);
        if auto {
            *cleanup.borrow_mut() = Some(watched);
        }
        return;
    }
    let keep = matches!(option("end"), NativeValue::Boolean(false));
    node_pipeline(args, callback, option("signal"), !keep);
}
