/// A typed value that can live inside a captured JavaScript binding.
///
/// Generated closures store bindings as traced `Gc` cells. Scalar and string
/// values have no outgoing heap edges; owning `Gc` handles expose their edge
/// to the cycle collector. Generated union values implement this trait by
/// delegating to their generated `Trace` implementation.
pub trait HeapValue: Clone + 'static {
    fn trace_value(&self, _tracer: &mut Tracer<'_>) {}
    /// Reject unsupported top-level thenable semantics without traversing containers.
    fn promise_resolution_error(&self) -> Option<&'static str> { None }
}

impl HeapValue for f64 {}
impl HeapValue for bool {}
impl HeapValue for usize {}
impl HeapValue for () {}
impl HeapValue for JsString {}
impl HeapValue for JsRegex {}
impl HeapValue for JsSymbol {}
impl HeapValue for JsUrl {}
impl HeapValue for JsSearchParams {}
impl HeapValue for JsError {}
impl HeapValue for Caught {}

impl<T: HeapValue> HeapValue for Option<T> {
    fn trace_value(&self, tracer: &mut Tracer<'_>) {
        if let Some(value) = self { value.trace_value(tracer); }
    }
    fn promise_resolution_error(&self) -> Option<&'static str> {
        self.as_ref().and_then(HeapValue::promise_resolution_error)
    }
}

impl<T> HeapValue for Gc<T>
where
    T: Trace + ClearEdges + 'static,
{
    fn trace_value(&self, tracer: &mut Tracer<'_>) {
        tracer.edge(self);
    }
}

type PromiseReaction<T> = Box<dyn FnOnce(Result<T, Caught>)>;
struct PendingPromiseReaction<T: HeapValue> {
    callback: PromiseReaction<T>,
    trace: Option<PromiseTrace>,
    /// Runs with the settlement instead of in its own job.
    immediate: bool,
}
type PromiseFinalizer = Box<dyn Fn(bool) -> bool>;
type AsyncTrampolineTask = Box<dyn FnOnce()>;

thread_local! {
    static PROMISE_FINALIZERS: RefCell<(usize, Vec<PromiseFinalizer>)> = RefCell::new((0, Vec::new()));
    static ASYNC_TRAMPOLINES: RefCell<HashMap<usize, VecDeque<AsyncTrampolineTask>>> = RefCell::new(HashMap::new());
}

struct AsyncTrampolineGuard(usize);

impl Drop for AsyncTrampolineGuard {
    fn drop(&mut self) {
        ASYNC_TRAMPOLINES.with(|slots| {
            slots.borrow_mut().remove(&self.0);
        });
    }
}

pub fn async_trampoline(key: usize, task: AsyncTrampolineTask) {
    let should_drain = ASYNC_TRAMPOLINES.with(|slots| {
        let mut slots = slots.borrow_mut();
        if let Some(queue) = slots.get_mut(&key) {
            queue.push_back(task);
            false
        } else {
            slots.insert(key, VecDeque::from([task]));
            true
        }
    });
    if !should_drain {
        return;
    }
    let _guard = AsyncTrampolineGuard(key);
    while let Some(task) = ASYNC_TRAMPOLINES.with(|slots| {
        slots.borrow_mut().get_mut(&key).and_then(VecDeque::pop_front)
    }) {
        task();
    }
}

enum PromiseState<T: HeapValue> {
    Pending(Vec<PendingPromiseReaction<T>>),
    Fulfilled(Option<T>),
    Rejected(Option<Caught>),
}

pub struct PromiseData<T: HeapValue> {
    state: PromiseState<T>,
    handled: bool,
    reported: bool,
    // Keep ordinary promises at one optional pointer of view overhead.
    view: Option<Rc<JsPromiseHandle>>,
    own: Option<Gc<PromiseProperties>>,
}

impl<T: HeapValue> Trace for PromiseData<T> {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(view) = &self.view { promise_handle_trace(view, tracer); }
        if let Some(own) = &self.own { tracer.edge(own); }
        if let PromiseState::Fulfilled(Some(value)) = &self.state {
            value.trace_value(tracer);
        }
        if let PromiseState::Pending(reactions) = &self.state {
            for reaction in reactions {
                if let Some(trace) = &reaction.trace { trace(tracer); }
            }
        }
    }
}

impl<T: HeapValue> ClearEdges for PromiseData<T> {
    fn clear_edges(&mut self) {
        self.view = None;
        self.own = None;
        self.state = PromiseState::Pending(Vec::new());
        self.handled = true;
    }
}

pub type JsPromise<T> = Gc<PromiseData<T>>;

pub type PromiseTrace = Rc<dyn Fn(&mut Tracer<'_>)>;
pub type PromiseCatchHook = Rc<dyn Fn(Box<dyn FnOnce(Caught)>) -> JsPromiseHandle>;
pub type PromiseObserveHook = Rc<dyn Fn(Box<dyn FnOnce(Result<Box<dyn Any>, Caught>)>)>;
pub type PromiseObserveTracedHook = Rc<dyn Fn(PromiseObserveCallback, PromiseTrace)>;
pub type UnhandledRejectionHandler = Rc<dyn Fn(Caught, JsPromiseHandle)>;
pub type RejectionHandledHandler = Rc<dyn Fn(JsPromiseHandle)>;

// Hooks borrow the source weakly. One traced heap node owns its strong edge,
// so cloned handles and cycles account for exactly the references they hold.
struct PromiseHandleEdges { trace: Option<PromiseTrace> }
impl Trace for PromiseHandleEdges {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(trace) = &self.trace { trace(tracer); }
    }
}
impl ClearEdges for PromiseHandleEdges {
    fn clear_edges(&mut self) { self.trace = None; }
}

#[derive(Clone)]
pub struct JsPromiseHandle {
    identity: usize,
    catch: PromiseCatchHook,
    observe: PromiseObserveHook,
    observe_traced: PromiseObserveTracedHook,
    poll: PromisePollHook,
    trace: Gc<PromiseHandleEdges>,
    own: Gc<PromiseProperties>,
}

pub fn promise_handle_identity(handle: &JsPromiseHandle) -> usize {
    handle.identity
}

pub fn promise_handle_catch(
    handle: &JsPromiseHandle,
    callback: Box<dyn FnOnce(Caught)>,
) -> JsPromiseHandle {
    (handle.catch)(callback)
}

/// A type-erased settlement callback (what `PromiseObserveHook` receives).
pub type PromiseObserveCallback = Box<dyn FnOnce(Result<Box<dyn Any>, Caught>)>;

/// Observe a handle's settlement once, type-erased (the effect kernel's async seam).
pub fn promise_handle_observe(handle: &JsPromiseHandle, callback: PromiseObserveCallback) {
    (handle.observe)(callback);
}

pub fn promise_handle_trace(handle: &JsPromiseHandle, tracer: &mut Tracer<'_>) {
    tracer.edge(&handle.trace);
    tracer.edge(&handle.own);
}

pub fn promise_set_unhandled_rejection_handler(
    handler: Option<UnhandledRejectionHandler>,
) {
    UNHANDLED_REJECTION_HANDLER.with(|slot| *slot.borrow_mut() = handler);
}

pub fn promise_set_rejection_handled_handler(
    handler: Option<RejectionHandledHandler>,
) {
    REJECTION_HANDLED_HANDLER.with(|slot| *slot.borrow_mut() = handler);
}

pub fn promise_to_handle<T: HeapValue>(promise: &JsPromise<T>) -> JsPromiseHandle {
    promise_to_mapped_handle(promise, |value| value)
}

pub fn promise_to_mapped_handle<T, U, F>(promise: &JsPromise<T>, map: F) -> JsPromiseHandle
where
    T: HeapValue,
    U: HeapValue,
    F: Fn(T) -> U + 'static,
{
    let identity = promise_view_identity(promise);
    let source = promise.downgrade();
    let observed_source = promise.downgrade();
    let traced_observed_source = promise.downgrade();
    let traced_source = promise.clone();
    let polled_source = promise.downgrade();
    let map = Rc::new(map);
    let poll_map = map.clone();
    let traced_map = map.clone();
    JsPromiseHandle {
        identity,
        own: promise_properties(promise),
        catch: Rc::new(move |callback| {
            let source = source.upgrade().expect("js-rust: cleared Promise handle");
            let result = promise_new::<()>();
            let target = result.clone();
            promise_then(
                &source,
                Box::new(move |outcome| match outcome {
                    Ok(_) => {
                        let _ = promise_fulfill(&target, ());
                    }
                    Err(reason) => {
                        let guard = target.clone();
                        promise_run_segment(&guard, move || {
                            callback(reason);
                            let _ = promise_fulfill(&target, ());
                        });
                    }
                }),
            );
            promise_to_handle(&result)
        }),
        observe: Rc::new(move |callback| {
            let observed_source = observed_source.upgrade().expect("js-rust: cleared Promise handle");
            let map = map.clone();
            promise_then(
                &observed_source,
                Box::new(move |outcome| {
                    callback(promise_view_map_outcome(outcome, map.as_ref()));
                }),
            );
        }),
        observe_traced: Rc::new(move |callback, trace| {
            let source = traced_observed_source.upgrade().expect("js-rust: cleared Promise handle");
            let map = traced_map.clone();
            promise_then_internal(&source, Box::new(move |outcome| {
                callback(promise_view_map_outcome(outcome, map.as_ref()));
            }), Some(trace), false);
        }),
        poll: Rc::new(move || {
            let polled_source = polled_source.upgrade().expect("js-rust: cleared Promise handle");
            promise_poll(&polled_source).map(|outcome| promise_view_map_outcome(outcome, poll_map.as_ref()))
        }),
        trace: Gc::new(PromiseHandleEdges { trace: Some(Rc::new(move |tracer| tracer.edge(&traced_source))) }),
    }
}

pub fn promise_from_handle<T: HeapValue>(handle: &JsPromiseHandle) -> JsPromise<T> {
    let result = promise_new();
    let target = result.clone();
    (handle.observe)(Box::new(move |outcome| match outcome {
        Ok(value) => {
            let value = *value
                .downcast::<T>()
                .expect("js-rust: dynamic promise handle payload type mismatch");
            let _ = promise_fulfill(&target, value);
        }
        Err(reason) => {
            let _ = promise_reject(&target, reason);
        }
    }));
    result
}

pub fn promise_new<T: HeapValue>() -> JsPromise<T> {
    let promise = Gc::new(PromiseData {
        state: PromiseState::Pending(Vec::new()),
        handled: false,
        reported: false,
        view: None,
        own: None,
    });
    let weak = promise.downgrade();
    PROMISE_FINALIZERS.with(|finalizers| {
        let mut finalizers = finalizers.borrow_mut();
        finalizers.0 += 1;
        if finalizers.0 >= 1024 {
            finalizers.1.retain(|finalize| finalize(false));
            finalizers.0 = 0;
        }
        finalizers.1.push(Box::new(move |clear| {
            let Some(promise) = weak.upgrade() else { return false; };
            if clear { promise.with_mut(ClearEdges::clear_edges); }
            true
        }));
    });
    promise
}

pub fn promises_finish() {
    let finalizers = PROMISE_FINALIZERS.with(|finalizers| {
        let mut finalizers = finalizers.borrow_mut();
        finalizers.0 = 0;
        std::mem::take(&mut finalizers.1)
    });
    for finalize in finalizers {
        let _ = finalize(true);
    }
}

pub fn promise_resolved<T: HeapValue>(value: T) -> JsPromise<T> {
    if let Some(message) = value.promise_resolution_error() {
        return promise_rejected(caught_value(error_new("Error", string(message))));
    }
    Gc::new(PromiseData {
        state: PromiseState::Fulfilled(Some(value)),
        handled: false,
        reported: false,
        view: None,
        own: None,
    })
}

pub fn promise_rejected<T: HeapValue>(reason: Caught) -> JsPromise<T> {
    let promise = promise_new();
    let _ = promise_reject(&promise, reason);
    promise
}

pub fn promise_track_entry(promise: &JsPromise<()>) {
    ENTRY_PROMISE_OUTCOME.with(|outcome| *outcome.borrow_mut() = None);
    promise_then(
        promise,
        Box::new(|outcome| ENTRY_PROMISE_OUTCOME.with(|slot| *slot.borrow_mut() = Some(outcome))),
    );
}

pub fn promise_entry_failed() -> bool {
    ENTRY_PROMISE_OUTCOME.with(|outcome| matches!(&*outcome.borrow(), Some(Err(_))))
}

pub fn promise_take_entry_outcome() -> Option<Result<(), Caught>> {
    ENTRY_PROMISE_OUTCOME.with(|outcome| outcome.borrow_mut().take())
}

pub fn promise_from_sync<T, F>(operation: F) -> JsPromise<T>
where
    T: HeapValue,
    F: FnOnce() -> T + 'static,
{
    let result = promise_new();
    let target = result.clone();
    async_work(operation, move |outcome| {
        let _ = match outcome {
            Ok(value) => promise_fulfill(&target, value),
            Err(reason) => promise_reject(&target, reason),
        };
    });
    result
}

pub fn promise_timeout(delay_ms: f64) -> JsPromise<()> {
    let promise = promise_new();
    let result = promise.clone();
    timer_set_timeout(
        Box::new(move || {
            let _ = promise_fulfill(&result, ());
        }),
        delay_ms,
    );
    promise
}

pub fn promise_immediate() -> JsPromise<()> {
    let promise = promise_new();
    let result = promise.clone();
    let _ = timer_set_immediate(Box::new(move || {
        let _ = promise_fulfill(&result, ());
    }));
    promise
}

pub fn promise_race<T: HeapValue>(entries: Vec<JsPromise<T>>) -> JsPromise<T> {
    let result = promise_new();
    for entry in entries {
        let target = result.clone();
        promise_then(
            &entry,
            Box::new(move |outcome| match outcome {
                Ok(value) => {
                    let _ = promise_fulfill(&target, value);
                }
                Err(reason) => {
                    let _ = promise_reject(&target, reason);
                }
            }),
        );
    }
    result
}

pub fn promise_race_add<T, U, F>(result: &JsPromise<U>, entry: &JsPromise<T>, adapt: F)
where
    T: HeapValue,
    U: HeapValue,
    F: FnOnce(T) -> U + 'static,
{
    let target = result.clone();
    promise_then(
        entry,
        Box::new(move |outcome| match outcome {
            Ok(value) => {
                let _ = promise_fulfill(&target, adapt(value));
            }
            Err(reason) => {
                let _ = promise_reject(&target, reason);
            }
        }),
    );
}

pub fn promise_all<T>(entries: &JsArray<JsPromise<T>>) -> JsPromise<JsArray<T>>
where
    T: HeapValue + ArrayElement,
{
    let entries = entries.with(|data| data.elements().into_owned());
    if entries.is_empty() {
        return promise_resolved(array_new(Vec::new()));
    }

    struct State<T>
    where
        T: HeapValue + ArrayElement,
    {
        result: JsPromise<JsArray<T>>,
        values: Vec<Option<T>>,
        remaining: usize,
        settled: bool,
    }

    let result = promise_new();
    let state = Rc::new(RefCell::new(State {
        result: result.clone(),
        values: vec![None; entries.len()],
        remaining: entries.len(),
        settled: false,
    }));
    for (index, entry) in entries.into_iter().enumerate() {
        let state = state.clone();
        promise_then(
            &entry,
            Box::new(move |outcome| {
                let action = {
                    let mut state = state.borrow_mut();
                    if state.settled {
                        return;
                    }
                    match outcome {
                        Ok(value) => {
                            state.values[index] = Some(value);
                            state.remaining -= 1;
                            if state.remaining != 0 {
                                return;
                            }
                            state.settled = true;
                            let values = std::mem::take(&mut state.values)
                                .into_iter()
                                .map(|value| value.expect("js-rust: missing Promise.all value"))
                                .collect();
                            (state.result.clone(), Ok(array_new(values)))
                        }
                        Err(reason) => {
                            state.settled = true;
                            state.values.clear();
                            (state.result.clone(), Err(reason))
                        }
                    }
                };
                match action {
                    (result, Ok(values)) => {
                        let _ = promise_fulfill(&result, values);
                    }
                    (result, Err(reason)) => {
                        let _ = promise_reject(&result, reason);
                    }
                }
            }),
        );
    }
    result
}

pub fn promise_all_void(entries: &JsArray<JsPromise<()>>) -> JsPromise<()> {
    let entries = entries.with(|data| data.elements().into_owned());
    if entries.is_empty() {
        return promise_resolved(());
    }

    struct State {
        result: JsPromise<()>,
        remaining: usize,
        settled: bool,
    }

    let result = promise_new();
    let state = Rc::new(RefCell::new(State {
        result: result.clone(),
        remaining: entries.len(),
        settled: false,
    }));
    for entry in entries {
        let state = state.clone();
        promise_then(
            &entry,
            Box::new(move |outcome| {
                let action = {
                    let mut state = state.borrow_mut();
                    if state.settled {
                        return;
                    }
                    match outcome {
                        Ok(()) => {
                            state.remaining -= 1;
                            if state.remaining != 0 {
                                return;
                            }
                            state.settled = true;
                            (state.result.clone(), Ok(()))
                        }
                        Err(reason) => {
                            state.settled = true;
                            (state.result.clone(), Err(reason))
                        }
                    }
                };
                match action {
                    (result, Ok(())) => {
                        let _ = promise_fulfill(&result, ());
                    }
                    (result, Err(reason)) => {
                        let _ = promise_reject(&result, reason);
                    }
                }
            }),
        );
    }
    result
}

fn promise_schedule<T: HeapValue>(reaction: PendingPromiseReaction<T>, outcome: Result<T, Caught>) {
    if reaction.immediate {
        (reaction.callback)(outcome);
        return;
    }
    timer_queue_microtask(Box::new(move || {
        let PendingPromiseReaction { callback, trace, .. } = reaction;
        let _root = trace;
        callback(outcome);
    }));
}

pub fn promise_then<T: HeapValue>(promise: &JsPromise<T>, reaction: PromiseReaction<T>) {
    promise_then_internal(promise, reaction, None, false);
}

/// The promise an async function awaits for `return promise`: the function's own
/// promise adopts the returned one in a job, so its settlement is seen one turn
/// later than a direct await of an already settled promise.
pub fn promise_returned<T: HeapValue>(source: &JsPromise<T>) -> JsPromise<T> {
    let result = promise_new();
    let target = result.clone();
    let source = source.clone();
    timer_queue_microtask(Box::new(move || {
        promise_then_internal(
            &source,
            Box::new(move |outcome| {
                let _ = match outcome {
                    Ok(value) => promise_fulfill(&target, value),
                    Err(reason) => promise_reject(&target, reason),
                };
            }),
            None,
            true,
        );
    }));
    result
}

/// Register a reaction whose captured frame is visible to cycle collection,
/// including through mapped Promise views.
pub fn promise_then_traced<T, F>(
    promise: &JsPromise<T>,
    frame: Gc<F>,
    callback: fn(Gc<F>, Result<T, Caught>),
)
where
    T: HeapValue,
    F: Trace + ClearEdges + 'static,
{
    let weak = frame.downgrade();
    let trace: PromiseTrace = Rc::new(move |tracer| tracer.edge(&frame));
    let reaction = Box::new(move |outcome| {
        let frame = weak.upgrade().expect("js-rust: cleared Promise reaction frame");
        callback(frame, outcome);
    });
    promise_then_internal(promise, reaction, Some(trace), false);
}

fn promise_then_internal<T: HeapValue>(promise: &JsPromise<T>, reaction: PromiseReaction<T>, trace: Option<PromiseTrace>, immediate: bool) {
    if let Some(view) = promise.with(|data| data.view.clone()) {
        let callback: PromiseObserveCallback = Box::new(move |outcome| reaction(promise_view_outcome(outcome)));
        if let Some(trace) = trace { (view.observe_traced)(callback, trace); }
        else { (view.observe)(callback); }
        return;
    }
    let registered_context = async_context_capture();
    let reaction: PromiseReaction<T> = Box::new(move |outcome| {
        let _context_guard = async_context_install(registered_context);
        reaction(outcome);
    });
    let mut reaction = Some(PendingPromiseReaction { callback: reaction, trace, immediate });
    let (settled, rejection_handled) = promise.with_mut(|data| {
        let rejection_handled = data.reported;
        data.reported = false;
        data.handled = true;
        let settled = match &mut data.state {
            PromiseState::Pending(reactions) => {
                reactions.push(reaction.take().expect("js-rust: missing promise reaction"));
                None
            }
            PromiseState::Fulfilled(value) => Some(Ok(value
                .as_ref()
                .expect("js-rust: cleared fulfilled promise")
                .clone())),
            PromiseState::Rejected(reason) => Some(Err(reason
                .as_ref()
                .expect("js-rust: cleared rejected promise")
                .clone())),
        };
        (settled, rejection_handled)
    });
    if rejection_handled {
        let handle = promise_to_handle(promise);
        let handler = REJECTION_HANDLED_HANDLER.with(|handler| handler.borrow().clone());
        if let Some(handler) = handler { handler(handle); }
    }
    if let Some(outcome) = settled {
        promise_schedule(
            reaction.expect("js-rust: settled promise consumed its reaction"),
            outcome,
        );
    }
}

/// The settled result of a promise, without handling its rejection.
pub fn promise_peek<T: HeapValue>(promise: &JsPromise<T>) -> Option<Result<T, Caught>> {
    if let Some(view) = promise.with(|data| data.view.clone()) {
        return (view.poll)().map(promise_view_outcome);
    }
    promise.with(|data| match &data.state {
        PromiseState::Pending(_) => None,
        PromiseState::Fulfilled(value) => value.clone().map(Ok),
        PromiseState::Rejected(reason) => reason.clone().map(Err),
    })
}

pub fn promise_poll<T: HeapValue>(promise: &JsPromise<T>) -> Option<Result<T, Caught>> {
    if let Some(view) = promise.with(|data| data.view.clone()) {
        return (view.poll)().map(promise_view_outcome);
    }
    let (settled, rejection_handled) = promise.with_mut(|data| {
        let rejection_handled = data.reported;
        data.reported = false;
        data.handled = true;
        let settled = match &data.state {
            PromiseState::Pending(_) => None,
            PromiseState::Fulfilled(value) => Some(Ok(value
                .as_ref()
                .expect("js-rust: cleared fulfilled promise")
                .clone())),
            PromiseState::Rejected(reason) => Some(Err(reason
                .as_ref()
                .expect("js-rust: cleared rejected promise")
                .clone())),
        };
        (settled, rejection_handled)
    });
    if rejection_handled {
        let handle = promise_to_handle(promise);
        let handler = REJECTION_HANDLED_HANDLER.with(|handler| handler.borrow().clone());
        if let Some(handler) = handler { handler(handle); }
    }
    settled
}

pub fn promise_map<T, U, F>(promise: &JsPromise<T>, map: F) -> JsPromise<U>
where
    T: HeapValue,
    U: HeapValue,
    F: FnOnce(T) -> U + 'static,
{
    let result = promise_new();
    let target = result.clone();
    promise_then(
        promise,
        Box::new(move |outcome| match outcome {
            Ok(value) => {
                let guard = target.clone();
                promise_run_segment(&guard, move || {
                    let mapped = map(value);
                    let _ = promise_fulfill(&target, mapped);
                });
            }
            Err(reason) => {
                let _ = promise_reject(&target, reason);
            }
        }),
    );
    result
}

pub fn promise_flat_map<T, U, F>(promise: &JsPromise<T>, map: F) -> JsPromise<U>
where
    T: HeapValue,
    U: HeapValue,
    F: FnOnce(T) -> JsPromise<U> + 'static,
{
    let result = promise_new();
    let target = result.clone();
    promise_then(
        promise,
        Box::new(move |outcome| match outcome {
            Ok(value) => {
                let guard = target.clone();
                promise_run_segment(&guard, move || {
                    let inner = map(value);
                    let forwarded = target.clone();
                    promise_then(&inner, Box::new(move |outcome| match outcome {
                        Ok(value) => { let _ = promise_fulfill(&forwarded, value); }
                        Err(reason) => { let _ = promise_reject(&forwarded, reason); }
                    }));
                });
            }
            Err(reason) => { let _ = promise_reject(&target, reason); }
        }),
    );
    result
}

pub fn promise_fulfill<T: HeapValue>(promise: &JsPromise<T>, value: T) -> bool {
    if promise.with(|data| data.view.is_some() || !matches!(&data.state, PromiseState::Pending(_))) { return false; }
    if let Some(message) = value.promise_resolution_error() {
        return promise_reject(promise, caught_value(error_new("Error", string(message))));
    }
    let reactions = promise.with_mut(|data| match &mut data.state {
        PromiseState::Pending(reactions) => Some(std::mem::take(reactions)),
        PromiseState::Fulfilled(_) | PromiseState::Rejected(_) => None,
    });
    let Some(reactions) = reactions else {
        return false;
    };
    promise.with_mut(|data| data.state = PromiseState::Fulfilled(Some(value.clone())));
    for reaction in reactions {
        promise_schedule(reaction, Ok(value.clone()));
    }
    true
}

pub fn promise_reject<T: HeapValue>(promise: &JsPromise<T>, reason: Caught) -> bool {
    if promise.with(|data| data.view.is_some()) { return false; }
    let reactions = promise.with_mut(|data| match &mut data.state {
        PromiseState::Pending(reactions) => Some(std::mem::take(reactions)),
        PromiseState::Fulfilled(_) | PromiseState::Rejected(_) => None,
    });
    let Some(reactions) = reactions else {
        return false;
    };
    promise.with_mut(|data| data.state = PromiseState::Rejected(Some(reason.clone())));
    for reaction in reactions {
        promise_schedule(reaction, Err(reason.clone()));
    }
    let candidate = promise.clone();
    PROMISE_CHECKS.with(|checks| {
        checks.borrow_mut().push_back(Box::new(move || {
            let unhandled = candidate.with_mut(|data| {
                if data.handled || data.reported {
                    return None;
                }
                let reason = match &data.state {
                    PromiseState::Rejected(Some(reason)) => reason.clone(),
                    PromiseState::Pending(_)
                    | PromiseState::Fulfilled(_)
                    | PromiseState::Rejected(None) => return None,
                };
                data.reported = true;
                Some(reason)
            });
            if let Some(reason) = unhandled {
                let handle = promise_to_handle(&candidate);
                let handler = UNHANDLED_REJECTION_HANDLER.with(|handler| handler.borrow().clone());
                let delivered = if let Some(handler) = handler {
                    candidate.with_mut(|data| data.handled = true);
                    handler(reason.clone(), handle);
                    true
                } else { false };
                if !delivered {
                    eprintln!("UnhandledPromiseRejection: {}", caught_to_string(&reason));
                    UNHANDLED_REJECTION.with(|flag| flag.set(true));
                }
            }
        }));
    });
    true
}

pub fn promise_unwrap<T: HeapValue>(outcome: Result<T, Caught>) -> T {
    match outcome {
        Ok(value) => value,
        Err(reason) => rethrow_caught(reason),
    }
}

/// Native await for control-flow shapes that have not yet been split into a
/// generated continuation frame. It drives the same timers, I/O and microtask
/// queues as the program root and rethrows a rejected promise at the await
/// expression. Specialized compiler frames remain non-blocking.
pub fn promise_block<T: HeapValue>(promise: &JsPromise<T>) -> T {
    loop {
        if let Some(outcome) = promise_poll(promise) {
            return promise_unwrap(outcome);
        }
        let settled = crate::run_event_loop_with_first_checkpoint(true, || {
            promise_poll(promise).is_some()
        });
        if !settled {
            throw_error("Promise resolution is still pending but the event loop has no referenced work".to_owned());
        }
    }
}

pub fn promise_run_segment<T, F>(promise: &JsPromise<T>, segment: F)
where
    T: HeapValue,
    F: FnOnce(),
{
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(segment)) {
        let _ = promise_reject(promise, caught_from_panic(payload));
    }
}

/// Resolve an async return via a thenable job, after enclosing finally bodies.
pub fn promise_adopt_return<T: HeapValue, U: HeapValue, F: FnOnce(T) -> U + 'static>(target: &JsPromise<U>, source: &JsPromise<T>, convert: F) {
    let target = target.clone();
    let source = source.clone();
    timer_queue_microtask(Box::new(move || {
        let destination = target.clone();
        promise_then(&source, Box::new(move |outcome| {
            promise_run_segment(&destination, || match outcome {
                Ok(value) => { let _ = promise_fulfill(&destination, convert(value)); }
                Err(reason) => { let _ = promise_reject(&destination, reason); }
            });
        }));
    }));
}

pub enum AsyncCompletion<T: HeapValue> {
    Fallthrough,
    Suspended,
    Return(T),
    Adopt(Box<dyn FnOnce(JsPromise<T>)>),
}

pub fn promise_try_segment<T: HeapValue, F>(segment: F) -> Result<AsyncCompletion<T>, Caught>
where
    F: FnOnce() -> AsyncCompletion<T>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(segment)) {
        Ok(completion) => Ok(completion),
        Err(payload) => Err(caught_from_panic(payload)),
    }
}

/// Payload of a shared lexical binding captured by one or more closures.
pub struct CellData<T: HeapValue> {
    value: Option<T>,
}

impl<T: HeapValue> Trace for CellData<T> {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(value) = &self.value {
            value.trace_value(tracer);
        }
    }
}

impl<T: HeapValue> ClearEdges for CellData<T> {
    fn clear_edges(&mut self) {
        self.value = None;
    }
}

pub type JsCell<T> = Gc<CellData<T>>;

pub fn cell_new<T: HeapValue>(value: T) -> JsCell<T> {
    Gc::new(CellData { value: Some(value) })
}

pub fn cell_empty<T: HeapValue>() -> JsCell<T> {
    Gc::new(CellData { value: None })
}

pub fn cell_get<T: HeapValue>(cell: &JsCell<T>) -> T {
    cell.with(|data| {
        data.value
            .as_ref()
            .expect("js-rust: read of an uninitialized captured binding")
            .clone()
    })
}

pub fn cell_get_tdz<T: HeapValue>(cell: &JsCell<T>, binding_name: &str) -> T {
    cell.with(|data| match &data.value {
        Some(value) => value.clone(),
        None => throw_reference_error(format!(
            "Cannot access '{binding_name}' before initialization"
        )),
    })
}

pub fn cell_set<T: HeapValue>(cell: &JsCell<T>, value: T) {
    cell.with_mut(|data| data.value = Some(value));
}
