type AbortNotify<T> = Rc<dyn Fn(&JsAbortSignal<T>)>;
/// Runs a JavaScript listener, given the signal and the listener.
type AbortCall<T> = fn(&JsAbortSignal<T>, T);

pub struct AbortSignalData<T: HeapValue> {
    aborted: bool,
    reason: Option<T>,
    dependents: Vec<GcWeak<AbortSignalData<T>>>,
    listeners: Vec<AbortListener<T>>,
    registered: u64,
    max_listeners: f64,
}

#[derive(Clone)]
struct AbortListener<T: HeapValue> {
    serial: u64,
    callback: AbortCallback<T>,
}

/// What an `abort` event reaches: a hook of the runtime with its identity, a
/// function given to `addEventListener`, or the current value of `onabort`.
#[derive(Clone)]
enum AbortCallback<T: HeapValue> {
    Hook(usize, AbortNotify<T>, Rc<dyn Fn(&mut Tracer<'_>)>),
    Listener(T, AbortCall<T>),
    Handler(T, AbortCall<T>),
}

impl<T: HeapValue> AbortSignalData<T> {
    fn listen(&mut self, callback: AbortCallback<T>) {
        self.registered += 1;
        self.listeners.push(AbortListener {
            serial: self.registered,
            callback,
        });
    }
}

impl<T: HeapValue> Trace for AbortSignalData<T> {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(reason) = &self.reason {
            reason.trace_value(tracer);
        }
        for listener in &self.listeners {
            match &listener.callback {
                AbortCallback::Hook(_, _, trace) => trace(tracer),
                AbortCallback::Listener(value, _) | AbortCallback::Handler(value, _) => {
                    value.trace_value(tracer);
                }
            }
        }
    }
}

impl<T: HeapValue> ClearEdges for AbortSignalData<T> {
    fn clear_edges(&mut self) {
        self.reason = None;
        self.dependents.clear();
        self.listeners.clear();
    }
}

pub type JsAbortSignal<T> = Gc<AbortSignalData<T>>;

pub fn abort_controller_new<T: HeapValue>() -> JsAbortSignal<T> {
    Gc::new(AbortSignalData {
        aborted: false,
        reason: None,
        dependents: Vec::new(),
        listeners: Vec::new(),
        registered: 0,
        max_listeners: 0.0,
    })
}

pub fn abort_signal_new_aborted<T: HeapValue>(reason: T) -> JsAbortSignal<T> {
    Gc::new(AbortSignalData {
        aborted: true,
        reason: Some(reason),
        dependents: Vec::new(),
        listeners: Vec::new(),
        registered: 0,
        max_listeners: 0.0,
    })
}

pub fn abort_signal_timeout<T: HeapValue>(delay_ms: f64, reason: T) -> JsAbortSignal<T> {
    let signal = abort_controller_new();
    let pending = signal.clone();
    let timer = timer_set_timeout_handle(
        Box::new(move || abort_controller_abort(&pending, reason.clone())),
        delay_ms,
    );
    timer_set_ref(timer, false);
    signal
}

pub fn abort_signal_any<T: HeapValue>(signals: Vec<JsAbortSignal<T>>) -> JsAbortSignal<T> {
    let combined = abort_controller_new();
    for signal in &signals {
        let reason = signal.with(|signal| {
            if signal.aborted {
                signal.reason.clone()
            } else {
                None
            }
        });
        if let Some(reason) = reason {
            abort_controller_abort(&combined, reason);
            return combined;
        }
    }
    for signal in signals {
        signal.with_mut(|signal| signal.dependents.push(combined.downgrade()));
    }
    combined
}

pub fn abort_signal_aborted<T: HeapValue>(signal: &JsAbortSignal<T>) -> bool {
    signal.with(|signal| signal.aborted)
}

pub fn abort_signal_reason<T: HeapValue>(signal: &JsAbortSignal<T>) -> Option<T> {
    signal.with(|signal| signal.reason.clone())
}

pub fn abort_signal_max_listeners<T: HeapValue>(signal: &JsAbortSignal<T>) -> f64 {
    signal.with(|signal| signal.max_listeners)
}

pub fn abort_signal_set_max_listeners<T: HeapValue>(signal: &JsAbortSignal<T>, value: f64) {
    signal.with_mut(|signal| signal.max_listeners = value);
}

pub fn abort_signal_add_listener<T: HeapValue>(
    signal: &JsAbortSignal<T>,
    identity: usize,
    notify: AbortNotify<T>,
    trace: Rc<dyn Fn(&mut Tracer<'_>)>,
) {
    signal.with_mut(|signal| {
        if !signal
            .listeners
            .iter()
            .any(|listener| listener.is_hook(identity))
        {
            signal.listen(AbortCallback::Hook(identity, notify, trace));
        }
    });
}

impl<T: HeapValue> AbortListener<T> {
    fn is_hook(&self, identity: usize) -> bool {
        matches!(self.callback, AbortCallback::Hook(own, ..) if own == identity)
    }

    fn is_listener(&self, callback: &T, same: impl Fn(&T, &T) -> bool) -> bool {
        matches!(&self.callback, AbortCallback::Listener(own, _) if same(own, callback))
    }
}

/// `signal.addEventListener("abort", callback)`: one registration per callback.
pub fn abort_signal_listen<T: HeapValue>(
    signal: &JsAbortSignal<T>,
    callback: T,
    same: impl Fn(&T, &T) -> bool,
    call: AbortCall<T>,
) {
    signal.with_mut(|signal| {
        if !signal
            .listeners
            .iter()
            .any(|listener| listener.is_listener(&callback, &same))
        {
            signal.listen(AbortCallback::Listener(callback, call));
        }
    });
}

pub fn abort_signal_unlisten<T: HeapValue>(
    signal: &JsAbortSignal<T>,
    callback: &T,
    same: impl Fn(&T, &T) -> bool,
) {
    signal.with_mut(|signal| {
        signal
            .listeners
            .retain(|listener| !listener.is_listener(callback, &same));
    });
}

/// Assign `signal.onabort`. The handler keeps the place of its first assignment.
pub fn abort_signal_set_handler<T: HeapValue>(
    signal: &JsAbortSignal<T>,
    handler: T,
    call: AbortCall<T>,
) {
    signal.with_mut(|signal| {
        for listener in &mut signal.listeners {
            if let AbortCallback::Handler(value, _) = &mut listener.callback {
                *value = handler;
                return;
            }
        }
        signal.listen(AbortCallback::Handler(handler, call));
    });
}

pub fn abort_signal_handler<T: HeapValue>(signal: &JsAbortSignal<T>) -> Option<T> {
    signal.with(|signal| {
        signal
            .listeners
            .iter()
            .find_map(|listener| match &listener.callback {
                AbortCallback::Handler(value, _) => Some(value.clone()),
                _ => None,
            })
    })
}

pub fn abort_signal_remove_listener<T: HeapValue>(signal: &JsAbortSignal<T>, identity: usize) {
    signal.with_mut(|signal| {
        signal
            .listeners
            .retain(|listener| !listener.is_hook(identity))
    });
}

/// Abort `signal` and the signals that follow it, then dispatch the event to
/// each of them in that order.
pub fn abort_controller_abort<T: HeapValue>(signal: &JsAbortSignal<T>, reason: T) {
    let mut aborted = Vec::new();
    abort_signal_mark(signal, &reason, &mut aborted);
    for signal in aborted {
        for listener in signal.with(|signal| signal.listeners.clone()) {
            // An earlier listener may have removed this one or replaced the
            // handler.
            let current = signal.with(|signal| {
                signal
                    .listeners
                    .iter()
                    .find(|current| current.serial == listener.serial)
                    .map(|current| current.callback.clone())
            });
            match current {
                Some(AbortCallback::Hook(_, notify, _)) => notify(&signal),
                Some(
                    AbortCallback::Listener(value, call) | AbortCallback::Handler(value, call),
                ) => call(&signal, value),
                None => {}
            }
        }
    }
}

fn abort_signal_mark<T: HeapValue>(
    signal: &JsAbortSignal<T>,
    reason: &T,
    aborted: &mut Vec<JsAbortSignal<T>>,
) {
    let dependents = signal.with_mut(|signal| {
        if signal.aborted {
            return None;
        }
        signal.aborted = true;
        signal.reason = Some(reason.clone());
        Some(std::mem::take(&mut signal.dependents))
    });
    let Some(dependents) = dependents else {
        return;
    };
    aborted.push(signal.clone());
    for dependent in dependents {
        if let Some(dependent) = dependent.upgrade() {
            abort_signal_mark(&dependent, reason, aborted);
        }
    }
}
