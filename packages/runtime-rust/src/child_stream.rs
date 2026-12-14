type ChildStreamTrace = Rc<dyn for<'a> Fn(&mut Tracer<'a>)>;

#[derive(Clone)]
struct ChildStreamDataListener {
    invoke: Rc<dyn Fn(JsBytes<u8>)>,
    trace: ChildStreamTrace,
    once: bool,
}

#[derive(Clone)]
struct ChildStreamEndListener {
    invoke: Rc<dyn Fn()>,
    trace: ChildStreamTrace,
}

struct ChildStreamErrorListener {
    invoke: Rc<dyn Fn(JsError)>,
    trace: ChildStreamTrace,
}

enum ChildPipeReader {
    Stdout(std::process::ChildStdout),
    Stderr(std::process::ChildStderr),
}

impl std::io::Read for ChildPipeReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Stdout(reader) => std::io::Read::read(reader, buffer),
            Self::Stderr(reader) => std::io::Read::read(reader, buffer),
        }
    }
}

enum ChildPipeEvent {
    Data(Vec<u8>),
    End,
    Error(String),
}

pub struct ChildStreamData {
    reader: Option<ChildPipeReader>,
    receiver: Option<std::sync::mpsc::Receiver<ChildPipeEvent>>,
    eof: bool,
    terminal_pending: bool,
    data_listeners: Vec<ChildStreamDataListener>,
    end_listeners: Vec<ChildStreamEndListener>,
    error_listeners: Vec<ChildStreamErrorListener>,
    web_cache: Option<Box<dyn ChildWebCache>>,
    web_pull: Option<Box<dyn ChildWebPull>>,
    bun_buffered: bool,
    read_error: Option<String>,
    encoding_utf8: bool,
}

impl Trace for ChildStreamData {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(cache) = &self.web_cache {
            cache.trace(tracer);
        }
        if let Some(pull) = &self.web_pull {
            pull.trace(tracer);
        }
        for listener in &self.data_listeners {
            (listener.trace)(tracer);
        }
        for listener in &self.end_listeners {
            (listener.trace)(tracer);
        }
        for listener in &self.error_listeners {
            (listener.trace)(tracer);
        }
    }
}

impl ClearEdges for ChildStreamData {
    fn clear_edges(&mut self) {
        self.reader = None;
        self.receiver = None;
        self.eof = true;
        self.terminal_pending = false;
        self.data_listeners.clear();
        self.end_listeners.clear();
        self.error_listeners.clear();
        self.web_cache = None;
        self.web_pull = None;
        self.read_error = None;
    }
}

pub type JsChildStream = Gc<ChildStreamData>;

thread_local! {
    static ASYNC_CHILD_STREAMS: RefCell<Vec<JsChildStream>> = const { RefCell::new(Vec::new()) };
}

fn child_stream_new(reader: ChildPipeReader) -> JsChildStream {
    let stream = Gc::new(ChildStreamData {
        reader: Some(reader),
        receiver: None,
        eof: false,
        terminal_pending: false,
        data_listeners: Vec::new(),
        end_listeners: Vec::new(),
        error_listeners: Vec::new(),
        web_cache: None,
        web_pull: None,
        bun_buffered: false,
        read_error: None,
        encoding_utf8: false,
    });
    ASYNC_CHILD_STREAMS.with(|streams| streams.borrow_mut().push(stream.clone()));
    stream
}

fn child_stream_husk() -> JsChildStream {
    Gc::new(ChildStreamData {
        reader: None,
        receiver: None,
        eof: false,
        terminal_pending: false,
        data_listeners: Vec::new(),
        end_listeners: Vec::new(),
        error_listeners: Vec::new(),
        web_cache: None,
        web_pull: None,
        bun_buffered: false,
        read_error: None,
        encoding_utf8: false,
    })
}

fn child_stream_start(stream: &JsChildStream) {
    let reader = stream.with_mut(|stream| stream.reader.take());
    let Some(mut reader) = reader else {
        return;
    };
    let (send, receiver): (Box<dyn Fn(ChildPipeEvent) -> bool + Send>, _) =
        if stream.with(|s| s.bun_buffered) {
            // Bun eagerly captures output even before .stdout is read, so
            // awaiting exited before consuming a large pipe cannot deadlock.
            let (sender, receiver) = std::sync::mpsc::channel();
            (Box::new(move |event| sender.send(event).is_ok()), receiver)
        } else {
            let (sender, receiver) = std::sync::mpsc::sync_channel(1);
            (Box::new(move |event| sender.send(event).is_ok()), receiver)
        };
    stream.with_mut(|stream| stream.receiver = Some(receiver));
    // Node listeners retain their bounded one-chunk backpressure boundary.
    let worker = std::thread::Builder::new()
        .name("js-rust-child-pipe".to_owned())
        .spawn(move || {
            loop {
                let mut buffer = vec![0_u8; 65_536];
                match std::io::Read::read(&mut reader, &mut buffer) {
                    Ok(0) => {
                        send(ChildPipeEvent::End);
                        break;
                    }
                    Ok(length) => {
                        buffer.truncate(length);
                        if !send(ChildPipeEvent::Data(buffer)) {
                            break;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        send(ChildPipeEvent::Error(error.to_string()));
                        break;
                    }
                }
            }
        });
    if let Err(error) = worker {
        // Keep delivery asynchronous so .on("data", ...).on("error", ...)
        // can install its error listener before the first read fails.
        stream.with_mut(|s| {
            s.receiver = None;
            s.read_error = Some(error.to_string());
            s.terminal_pending = true;
        });
    }
}

pub fn child_stream_on_data(
    stream: &JsChildStream,
    callback: Rc<dyn Fn(JsBytes<u8>)>,
    trace: ChildStreamTrace,
    once: bool,
) {
    let should_start = stream.with_mut(|stream| {
        if stream.eof {
            return false;
        }
        stream.data_listeners.push(ChildStreamDataListener {
            invoke: callback,
            trace,
            once,
        });
        stream.receiver.is_none() && stream.reader.is_some()
    });
    if should_start {
        child_stream_start(stream);
    }
}

pub fn child_stream_set_encoding_utf8(stream: &JsChildStream) {
    stream.with_mut(|stream| stream.encoding_utf8 = true);
}

pub fn child_stream_encoding_utf8(stream: &JsChildStream) -> bool {
    stream.with(|stream| stream.encoding_utf8)
}

pub fn child_stream_on_end(
    stream: &JsChildStream,
    callback: Rc<dyn Fn()>,
    trace: ChildStreamTrace,
) {
    stream.with_mut(|stream| {
        if !stream.eof {
            stream.end_listeners.push(ChildStreamEndListener {
                invoke: callback,
                trace,
            });
        }
    });
}

/// Like an end listener, an error listener alone does not start flowing data.
pub fn child_stream_on_error(
    stream: &JsChildStream,
    callback: Rc<dyn Fn(JsError)>,
    trace: ChildStreamTrace,
) {
    stream.with_mut(|stream| {
        if !stream.eof {
            stream.error_listeners.push(ChildStreamErrorListener {
                invoke: callback,
                trace,
            });
        }
    });
}

fn child_stream_poll(stream: &JsChildStream) -> Option<ChildPipeEvent> {
    stream.with(|stream| {
        if stream.eof {
            return None;
        }
        if stream.terminal_pending {
            return Some(match &stream.read_error {
                Some(message) => ChildPipeEvent::Error(message.clone()),
                None => ChildPipeEvent::End,
            });
        }
        if stream.data_listeners.is_empty() && stream.web_pull.is_none() {
            return None;
        }
        let receiver = stream.receiver.as_ref()?;
        match receiver.try_recv() {
            Ok(event) => Some(event),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(ChildPipeEvent::End),
        }
    })
}

fn child_stream_wait(
    stream: &JsChildStream,
    timeout: std::time::Duration,
) -> Option<ChildPipeEvent> {
    stream.with(|stream| {
        if stream.eof || (stream.data_listeners.is_empty() && stream.web_pull.is_none()) {
            return None;
        }
        let receiver = stream.receiver.as_ref()?;
        match receiver.recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Some(ChildPipeEvent::End),
        }
    })
}

fn child_stream_dispatch(stream: &JsChildStream, event: ChildPipeEvent) -> bool {
    match event {
        ChildPipeEvent::Data(bytes) => {
            if let Some(pull) = stream.with_mut(|s| s.web_pull.take()) {
                pull.settle(Ok(Some(bytes_from_vec(bytes))));
                return false;
            }
            let listeners = stream.with_mut(|stream| {
                let snapshot = stream.data_listeners.clone();
                stream.data_listeners.retain(|listener| !listener.once);
                snapshot
            });
            // Node delivers child stream `data` chunks as Buffers (web
            // stream pulls above stay plain Uint8Array chunks).
            let chunk = bytes_from_vec(bytes);
            chunk.with_mut(|data| data.buffer = true);
            for listener in listeners {
                (listener.invoke)(chunk.clone());
            }
            false
        }
        ChildPipeEvent::End => {
            child_stream_remove(stream);
            if let Some(pull) = stream.with_mut(|s| s.web_pull.take()) {
                pull.settle(Ok(None));
            }
            let listeners = stream.with_mut(|stream| {
                stream.eof = true;
                stream.terminal_pending = false;
                stream.reader = None;
                stream.receiver = None;
                stream.data_listeners.clear();
                stream.error_listeners.clear();
                std::mem::take(&mut stream.end_listeners)
            });
            for listener in listeners {
                (listener.invoke)();
            }
            true
        }
        ChildPipeEvent::Error(message) => {
            // A failed read terminates without a successful 'end'. Detach
            // before invoking user code, which may throw or re-enter the loop.
            child_stream_remove(stream);
            let error = error_new("Error", string(&message));
            let (listeners, pull, buffered) = stream.with_mut(|s| {
                s.read_error = Some(message);
                s.eof = true;
                s.terminal_pending = false;
                s.reader = None;
                s.receiver = None;
                s.data_listeners.clear();
                s.end_listeners.clear();
                (
                    std::mem::take(&mut s.error_listeners),
                    s.web_pull.take(),
                    s.bun_buffered,
                )
            });
            if let Some(pull) = pull {
                pull.settle(Err(caught_value(error.clone())));
            } else if !buffered && listeners.is_empty() {
                throw_value(error);
            }
            for listener in listeners {
                (listener.invoke)(error.clone());
            }
            true
        }
    }
}

fn child_stream_remove(stream: &JsChildStream) {
    ASYNC_CHILD_STREAMS.with(|streams| {
        streams
            .borrow_mut()
            .retain(|candidate| !candidate.ptr_eq(stream));
    });
}

fn child_streams_dispatch_one() -> bool {
    let ready = ASYNC_CHILD_STREAMS.with(|streams| {
        streams
            .borrow()
            .iter()
            .rev()
            .find_map(|stream| child_stream_poll(stream).map(|event| (stream.clone(), event)))
    });
    let Some((stream, event)) = ready else {
        return false;
    };
    child_stream_dispatch(&stream, event);
    true
}

fn child_stream_drain_after_exit(stream: &JsChildStream) {
    // A direct nonblocking fd drain would require unsafe platform calls.
    // Give the safe reader worker one short, bounded scheduling window so
    // ordinary EOF precedes `exit`; inherited grandchild fds cannot stall us.
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(10);
    for _ in 0..256 {
        let event = child_stream_poll(stream).or_else(|| {
            deadline
                .checked_duration_since(std::time::Instant::now())
                .and_then(|remaining| child_stream_wait(stream, remaining))
        });
        let Some(event) = event else {
            break;
        };
        if child_stream_dispatch(stream, event) {
            break;
        }
    }
}

fn child_stream_fail(stream: &JsChildStream) {
    let register = stream.with_mut(|stream| {
        if stream.eof || stream.terminal_pending {
            return false;
        }
        stream.terminal_pending = true;
        true
    });
    if register {
        ASYNC_CHILD_STREAMS.with(|streams| streams.borrow_mut().push(stream.clone()));
    }
}

fn child_streams_pending() -> bool {
    ASYNC_CHILD_STREAMS.with(|streams| {
        streams.borrow().iter().any(|stream| {
            stream.with(|stream| {
                !stream.eof
                    && (stream.terminal_pending
                        || !stream.data_listeners.is_empty()
                        || stream.web_pull.is_some())
            })
        })
    })
}

fn child_streams_finish() {
    let streams = ASYNC_CHILD_STREAMS.with(|streams| std::mem::take(&mut *streams.borrow_mut()));
    for stream in streams {
        stream.with_mut(ClearEdges::clear_edges);
    }
}

#[cfg(test)]
mod child_stream_error_tests {
    use super::*;

    #[test]
    fn read_error_notifies_in_order_without_emitting_end() {
        let pipe = child_stream_husk();
        let (sender, receiver) = std::sync::mpsc::channel();
        pipe.with_mut(|s| s.receiver = Some(receiver));
        ASYNC_CHILD_STREAMS.with(|streams| streams.borrow_mut().push(pipe.clone()));
        let events = Rc::new(RefCell::new(Vec::new()));
        for index in 0..2 {
            let events = events.clone();
            child_stream_on_error(
                &pipe,
                Rc::new(move |error| {
                    assert_eq!(error_name(&error), string("Error"));
                    assert_eq!(error_message(&error), string("fixture read failure"));
                    events.borrow_mut().push((index, error));
                }),
                Rc::new(|_| {}),
            );
        }
        child_stream_on_end(&pipe, Rc::new(|| panic!("unexpected end")), Rc::new(|_| {}));
        sender
            .send(ChildPipeEvent::Error("fixture read failure".into()))
            .unwrap();
        assert!(
            child_stream_poll(&pipe).is_none(),
            "listeners must not start flow"
        );
        child_stream_on_data(
            &pipe,
            Rc::new(|_| panic!("unexpected data")),
            Rc::new(|_| {}),
            false,
        );
        assert!(child_streams_dispatch_one());
        let events = events.borrow();
        assert_eq!(events.len(), 2);
        assert_eq!((events[0].0, events[1].0), (0, 1));
        assert_eq!(error_identity(&events[0].1), error_identity(&events[1].1));
        assert!(pipe.with(|s| s.eof
            && s.receiver.is_none()
            && s.error_listeners.is_empty()
            && s.end_listeners.is_empty()
            && s.data_listeners.is_empty()));
        assert!(!child_streams_dispatch_one());
    }

    #[test]
    fn unhandled_child_read_error_throws_after_detaching() {
        let pipe = child_stream_husk();
        ASYNC_CHILD_STREAMS.with(|streams| streams.borrow_mut().push(pipe.clone()));
        let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            child_stream_dispatch(&pipe, ChildPipeEvent::Error("unhandled read".into()));
        }))
        .unwrap_err();
        let caught = caught_from_panic(failure);
        assert_eq!(caught_error_message(&caught), string("unhandled read"));
        assert!(pipe.with(|s| s.eof));
        assert!(ASYNC_CHILD_STREAMS.with(|streams| streams.borrow().is_empty()));
    }

    #[test]
    fn terminal_read_failure_and_normal_eof_are_distinct() {
        let failed = child_stream_husk();
        failed.with_mut(|s| {
            s.read_error = Some("reader unavailable".into());
            s.terminal_pending = true;
        });
        let seen = Rc::new(Cell::new(false));
        let called = seen.clone();
        child_stream_on_error(
            &failed,
            Rc::new(move |error| {
                assert_eq!(error_message(&error), string("reader unavailable"));
                called.set(true);
            }),
            Rc::new(|_| {}),
        );
        assert!(child_stream_dispatch(
            &failed,
            child_stream_poll(&failed).unwrap()
        ));
        assert!(seen.get());
        assert!(child_stream_poll(&failed).is_none());

        let normal = child_stream_husk();
        child_stream_on_error(
            &normal,
            Rc::new(|_| panic!("unexpected error on EOF")),
            Rc::new(|_| {}),
        );
        assert!(child_stream_dispatch(&normal, ChildPipeEvent::End));
        assert!(normal.with(|s| s.error_listeners.is_empty()));
    }
}
