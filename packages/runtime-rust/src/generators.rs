#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GeneratorState {
    Unstarted,
    Suspended,
    Executing,
    Done,
}

pub enum GeneratorCommand<N, R> {
    Next(N),
    Return(Option<R>),
    Throw(Caught),
}

pub enum GeneratorStep<Y, R> {
    Yielded(Y),
    Returned(Option<R>),
}

type GeneratorContinuation<Y, R, N> =
    Box<dyn FnOnce(JsGenerator<Y, R, N>, GeneratorCommand<N, R>) -> GeneratorStep<Y, R>>;
type GeneratorPanicHandler<Y, R, N> =
    Box<dyn FnOnce(JsGenerator<Y, R, N>, Caught) -> GeneratorStep<Y, R>>;

struct GeneratorData<Y, R, N> {
    state: GeneratorState,
    continuation: Option<GeneratorContinuation<Y, R, N>>,
    panic_handlers: Vec<GeneratorPanicHandler<Y, R, N>>,
    next_argument_present: bool,
}

/// Safe, synchronous JavaScript generator handle. The suspended continuation
/// owns its typed cells; no native stack or unsafe coroutine support is used.
pub struct JsGenerator<Y, R, N>(Rc<RefCell<GeneratorData<Y, R, N>>>);

impl<Y, R, N> Clone for JsGenerator<Y, R, N> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<Y, R, N> HeapValue for JsGenerator<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: Clone + 'static,
{
}

pub fn generator_new<Y, R, N, F>(start: F) -> JsGenerator<Y, R, N>
where
    F: FnOnce(JsGenerator<Y, R, N>, GeneratorCommand<N, R>) -> GeneratorStep<Y, R>
        + 'static,
{
    JsGenerator(Rc::new(RefCell::new(GeneratorData {
        state: GeneratorState::Unstarted,
        continuation: Some(Box::new(start)),
        panic_handlers: Vec::new(),
        next_argument_present: false,
    })))
}

pub fn generator_push_panic_handler<Y, R, N, F>(generator: &JsGenerator<Y, R, N>, handler: F)
where
    F: FnOnce(JsGenerator<Y, R, N>, Caught) -> GeneratorStep<Y, R> + 'static,
{
    let mut data = generator.0.borrow_mut();
    assert_eq!(data.state, GeneratorState::Executing);
    data.panic_handlers.push(Box::new(handler));
}

pub fn generator_pop_panic_handler<Y, R, N>(generator: &JsGenerator<Y, R, N>) {
    let mut data = generator.0.borrow_mut();
    assert_eq!(data.state, GeneratorState::Executing);
    let _ = data
        .panic_handlers
        .pop()
        .expect("js-rust: generator panic-handler stack underflow");
}

pub fn generator_suspend<Y, R, N, F>(generator: &JsGenerator<Y, R, N>, continuation: F)
where
    F: FnOnce(JsGenerator<Y, R, N>, GeneratorCommand<N, R>) -> GeneratorStep<Y, R>
        + 'static,
{
    let mut data = generator.0.borrow_mut();
    assert_eq!(data.state, GeneratorState::Executing);
    assert!(data.continuation.is_none());
    data.state = GeneratorState::Suspended;
    data.continuation = Some(Box::new(continuation));
}

fn generator_resume<Y, R, N>(
    generator: &JsGenerator<Y, R, N>,
    command: GeneratorCommand<N, R>,
    next_argument_present: bool,
) -> GeneratorStep<Y, R> {
    let continuation = {
        let mut data = generator.0.borrow_mut();
        match data.state {
            GeneratorState::Done => {
                return match command {
                    GeneratorCommand::Next(_) => GeneratorStep::Returned(None),
                    GeneratorCommand::Return(value) => GeneratorStep::Returned(value),
                    GeneratorCommand::Throw(reason) => rethrow_caught(reason),
                };
            }
            GeneratorState::Executing => {
                throw_type_error("Generator is already running".to_owned());
            }
            GeneratorState::Unstarted => match command {
                GeneratorCommand::Return(value) => {
                    data.state = GeneratorState::Done;
                    data.continuation = None;
                    data.panic_handlers.clear();
                    return GeneratorStep::Returned(value);
                }
                GeneratorCommand::Throw(reason) => {
                    data.state = GeneratorState::Done;
                    data.continuation = None;
                    data.panic_handlers.clear();
                    rethrow_caught(reason);
                }
                GeneratorCommand::Next(value) => {
                    data.state = GeneratorState::Executing;
                    data.next_argument_present = next_argument_present;
                    let continuation = data
                        .continuation
                        .take()
                        .expect("js-rust: unstarted generator without continuation");
                    drop(data);
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        continuation(generator.clone(), GeneratorCommand::Next(value))
                    }));
                    return generator_finish_resume(generator, outcome);
                }
            },
            GeneratorState::Suspended => {
                data.state = GeneratorState::Executing;
                data.next_argument_present = next_argument_present;
                data.continuation
                    .take()
                    .expect("js-rust: suspended generator without continuation")
            }
        }
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        continuation(generator.clone(), command)
    }));
    generator_finish_resume(generator, outcome)
}

fn generator_finish_resume<Y, R, N>(
    generator: &JsGenerator<Y, R, N>,
    outcome: std::thread::Result<GeneratorStep<Y, R>>,
) -> GeneratorStep<Y, R> {
    match outcome {
        Ok(step) => {
            let mut data = generator.0.borrow_mut();
            match &step {
                GeneratorStep::Yielded(_) => {
                    assert_eq!(data.state, GeneratorState::Suspended);
                    assert!(data.continuation.is_some());
                }
                GeneratorStep::Returned(_) => {
                    data.state = GeneratorState::Done;
                    data.continuation = None;
                    data.panic_handlers.clear();
                }
            }
            step
        }
        Err(payload) => {
            let handler = {
                let mut data = generator.0.borrow_mut();
                data.state = GeneratorState::Done;
                data.continuation = None;
                data.panic_handlers.pop()
            };
            let Some(handler) = handler else {
                std::panic::resume_unwind(payload);
            };
            let reason = caught_from_panic(payload);
            generator.0.borrow_mut().state = GeneratorState::Executing;
            let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                handler(generator.clone(), reason)
            }));
            generator_finish_resume(generator, handled)
        }
    }
}

pub fn generator_next<Y, R, N>(generator: &JsGenerator<Y, R, N>, value: N) -> GeneratorStep<Y, R> {
    generator_resume(generator, GeneratorCommand::Next(value), true)
}

/// Resume an iterator without an argument, as required by `for...of`.
pub fn generator_next_without_arg<Y, R, N>(
    generator: &JsGenerator<Y, R, N>,
    value: N,
) -> GeneratorStep<Y, R> {
    generator_resume(generator, GeneratorCommand::Next(value), false)
}

/// Whether the currently executing next command supplied an argument.
pub fn generator_next_has_argument<Y, R, N>(generator: &JsGenerator<Y, R, N>) -> bool {
    generator.0.borrow().next_argument_present
}

pub fn generator_return<Y, R, N>(
    generator: &JsGenerator<Y, R, N>,
    value: Option<R>,
) -> GeneratorStep<Y, R> {
    generator_resume(generator, GeneratorCommand::Return(value), false)
}

pub fn generator_throw<Y, R, N>(
    generator: &JsGenerator<Y, R, N>,
    reason: Caught,
) -> GeneratorStep<Y, R> {
    generator_resume(generator, GeneratorCommand::Throw(reason), false)
}

fn array_generator_step<T: ArrayElement, N: Clone + 'static>(
    generator: JsGenerator<T, (), N>,
    iterator: JsArrayIterator<T>,
    absent: Option<T>,
    command: GeneratorCommand<N, ()>,
) -> GeneratorStep<T, ()> {
    match command {
        GeneratorCommand::Next(_) => match match &absent {
            Some(value) => array_iterator_next_or(&iterator, value.clone()),
            None => array_iterator_next(&iterator),
        } {
            Some(ArrayIteratorItem::Value(value)) => {
                let next_iterator = iterator.clone();
                generator_suspend(&generator, move |generator, command| {
                    array_generator_step(generator, next_iterator, absent, command)
                });
                GeneratorStep::Yielded(value)
            }
            None => GeneratorStep::Returned(None),
            Some(ArrayIteratorItem::Entry(..) | ArrayIteratorItem::Key(_)) => {
                unreachable!("value iterator returned a non-value array item")
            }
        },
        GeneratorCommand::Return(value) => GeneratorStep::Returned(value),
        GeneratorCommand::Throw(reason) => rethrow_caught(reason),
    }
}

/// The built-in Array iterator protocol represented as a native generator.
/// The iterator retains the source array and reads its live length/value at
/// each resume, matching `yield* array` rather than snapshotting the elements.
pub fn generator_from_array<T: ArrayElement, N: Clone + 'static>(
    array: JsArray<T>,
) -> JsGenerator<T, (), N> {
    let iterator = array_iterator_new(&array, ArrayIteratorKind::Values);
    generator_new(move |generator, command| array_generator_step(generator, iterator, None, command))
}

/// Array iteration with an explicit representation for absent elements.
pub fn generator_from_array_or<T: ArrayElement, N: Clone + 'static>(
    array: JsArray<T>,
    absent: T,
) -> JsGenerator<T, (), N> {
    let iterator = array_iterator_new(&array, ArrayIteratorKind::Values);
    generator_new(move |generator, command| {
        array_generator_step(generator, iterator, Some(absent), command)
    })
}

pub fn generator_ptr_eq<Y, R, N>(
    left: &JsGenerator<Y, R, N>,
    right: &JsGenerator<Y, R, N>,
) -> bool {
    Rc::ptr_eq(&left.0, &right.0)
}

/// What one async-generator body step hands its driver.
pub enum AsyncGeneratorYield<Y> {
    /// A yielded value that is no promise: awaiting it takes one turn.
    Value(Y),
    /// A yielded value the body has awaited already.
    Settled(Y),
    /// An await: the body resumes with the settled outcome.
    Await(AsyncGeneratorAwait),
    /// `yield*`: every request goes to the delegate until it completes.
    Delegate(AsyncGeneratorDelegate<Y>),
}

/// The type-erased resume value of an async-generator body: a `.next(value)` argument
/// or an awaited result. Resume sites recover the static type with a checked downcast.
pub type AsyncGeneratorInput = Box<dyn Any>;
pub type AsyncGeneratorAwait =
    Box<dyn FnOnce(Box<dyn FnOnce(Result<AsyncGeneratorInput, Caught>)>)>;
pub type AsyncGeneratorBody<Y, R> = JsGenerator<AsyncGeneratorYield<Y>, R, AsyncGeneratorInput>;

/// Forwards one request to the iterator behind a `yield*` and reports what came
/// of it, failures included, through the callback.
pub type AsyncGeneratorDelegate<Y> =
    Rc<dyn Fn(AsyncGeneratorDelegateRequest, Box<dyn FnOnce(AsyncGeneratorDelegated<Y>)>)>;

pub enum AsyncGeneratorDelegateRequest {
    Start,
    Next(AsyncGeneratorInput),
    Return(Option<AsyncGeneratorInput>),
    Throw(Caught),
}

pub enum AsyncGeneratorDelegated<Y> {
    Yielded(Y),
    /// The delegate is done: the `yield*` expression has this value.
    Finished(AsyncGeneratorInput),
    /// The delegate is done with a `.return()`: the generator returns.
    Returned(Option<AsyncGeneratorInput>),
    Failed(Caught),
}

#[derive(Clone)]
pub enum AsyncGeneratorStep<Y, R> {
    Yielded(Y),
    Returned(Option<R>),
}

impl<Y: Clone + 'static, R: Clone + 'static> HeapValue for AsyncGeneratorStep<Y, R> {}

enum AsyncGeneratorRequest<N, R> {
    Next(N),
    Return(AsyncGeneratorReturn<R>),
    Throw(Caught),
}

/// The argument of `.return()`, which the generator awaits before it completes.
enum AsyncGeneratorReturn<R> {
    Value(Option<R>),
    Await(AsyncGeneratorReturnAwait<R>),
}

type AsyncGeneratorReturnAwait<R> = Box<dyn FnOnce(Box<dyn FnOnce(Result<R, Caught>)>)>;

/// Settles the promise of one request.
type AsyncGeneratorAnswer<Y, R> = Box<dyn FnOnce(Result<AsyncGeneratorStep<Y, R>, Caught>)>;

type AsyncGeneratorQueue<Y, R, N> =
    VecDeque<(AsyncGeneratorRequest<N, R>, AsyncGeneratorAnswer<Y, R>)>;

struct AsyncGeneratorData<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
{
    body: AsyncGeneratorBody<Y, R>,
    delegate: Option<AsyncGeneratorDelegate<Y>>,
    queue: AsyncGeneratorQueue<Y, R, N>,
    running: bool,
    done: bool,
}

type AsyncGeneratorSend<Y, R, N> =
    Box<dyn Fn(AsyncGeneratorRequest<N, R>, AsyncGeneratorAnswer<Y, R>)>;

/// The same generator read through other channel representations. Requests go to
/// its own queue and their answers convert as they settle, without an extra turn.
struct AsyncGeneratorView<Y, R, N> {
    identity: usize,
    send: AsyncGeneratorSend<Y, R, N>,
}

enum AsyncGeneratorHandle<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
{
    Body(Rc<RefCell<AsyncGeneratorData<Y, R, N>>>),
    View(Rc<AsyncGeneratorView<Y, R, N>>),
}

/// Safe JavaScript async generator: requests queue in call order, each answers a
/// promise, and the body runs one request at a time over the synchronous generator
/// protocol, parking on awaits without a native stack.
pub struct JsAsyncGenerator<Y, R, N>(AsyncGeneratorHandle<Y, R, N>)
where
    Y: Clone + 'static,
    R: Clone + 'static;

impl<Y: Clone + 'static, R: Clone + 'static, N> Clone for JsAsyncGenerator<Y, R, N> {
    fn clone(&self) -> Self {
        Self(match &self.0 {
            AsyncGeneratorHandle::Body(data) => AsyncGeneratorHandle::Body(data.clone()),
            AsyncGeneratorHandle::View(view) => AsyncGeneratorHandle::View(view.clone()),
        })
    }
}

impl<Y: Clone + 'static, R: Clone + 'static, N> JsAsyncGenerator<Y, R, N> {
    fn identity(&self) -> usize {
        match &self.0 {
            AsyncGeneratorHandle::Body(data) => Rc::as_ptr(data).cast::<()>() as usize,
            AsyncGeneratorHandle::View(view) => view.identity,
        }
    }
}

impl<Y, R, N> HeapValue for JsAsyncGenerator<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: Clone + 'static,
{
}

// Generator handles retain their suspended state through the same shared Rc
// when stored in an array. Their HeapValue implementation already defines
// their tracing contract for closures and queued requests.
impl<Y, R, N> ArrayElement for JsAsyncGenerator<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: Clone + 'static,
{
    fn trace_element(&self, tracer: &mut Tracer<'_>) {
        self.trace_value(tracer);
    }
}

pub fn async_generator_new<Y, R, N, F>(start: F) -> JsAsyncGenerator<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    F: FnOnce(
            AsyncGeneratorBody<Y, R>,
            GeneratorCommand<AsyncGeneratorInput, R>,
        ) -> GeneratorStep<AsyncGeneratorYield<Y>, R>
        + 'static,
{
    let data = AsyncGeneratorData {
        body: generator_new(start),
        delegate: None,
        queue: VecDeque::new(),
        running: false,
        done: false,
    };
    JsAsyncGenerator(AsyncGeneratorHandle::Body(Rc::new(RefCell::new(data))))
}

/// Reads `source` through other resume, completion, yield and return
/// representations.
pub fn async_generator_view<Y, R, N, SourceY, SourceR, SourceN>(
    source: &JsAsyncGenerator<SourceY, SourceR, SourceN>,
    next: impl Fn(N) -> SourceN + 'static,
    completion: impl Fn(R) -> SourceR + 'static,
    yielded: impl Fn(SourceY) -> Y + 'static,
    returned: impl Fn(SourceR) -> R + 'static,
) -> JsAsyncGenerator<Y, R, N>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
    SourceY: Clone + 'static,
    SourceR: Clone + 'static,
    SourceN: 'static,
{
    fn protect<T>(convert: impl FnOnce() -> T) -> Result<T, Caught> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(convert)).map_err(caught_from_panic)
    }
    let source = source.clone();
    let identity = source.identity();
    let convert = Rc::new(move |step| match step {
        AsyncGeneratorStep::Yielded(value) => AsyncGeneratorStep::Yielded(yielded(value)),
        AsyncGeneratorStep::Returned(value) => AsyncGeneratorStep::Returned(value.map(&returned)),
    });
    let completion = Rc::new(completion);
    let send = move |request, answer: AsyncGeneratorAnswer<Y, R>| {
        let request = protect(|| match request {
            AsyncGeneratorRequest::Next(value) => AsyncGeneratorRequest::Next(next(value)),
            AsyncGeneratorRequest::Return(AsyncGeneratorReturn::Value(value)) => {
                AsyncGeneratorRequest::Return(AsyncGeneratorReturn::Value(
                    value.map(completion.as_ref()),
                ))
            }
            AsyncGeneratorRequest::Return(AsyncGeneratorReturn::Await(subscribe)) => {
                let completion = completion.clone();
                AsyncGeneratorRequest::Return(AsyncGeneratorReturn::Await(Box::new(
                    move |resume| {
                        subscribe(Box::new(move |outcome| {
                            resume(outcome.and_then(|value| protect(|| completion(value))));
                        }));
                    },
                )))
            }
            AsyncGeneratorRequest::Throw(reason) => AsyncGeneratorRequest::Throw(reason),
        });
        let convert = convert.clone();
        match request {
            Ok(request) => async_generator_send(
                &source,
                request,
                Box::new(move |outcome| {
                    answer(outcome.and_then(|step| protect(|| convert(step))));
                }),
            ),
            Err(reason) => answer(Err(reason)),
        }
    };
    JsAsyncGenerator(AsyncGeneratorHandle::View(Rc::new(AsyncGeneratorView {
        identity,
        send: Box::new(send),
    })))
}

pub fn async_generator_await<Y, T: HeapValue>(promise: JsPromise<T>) -> AsyncGeneratorYield<Y> {
    AsyncGeneratorYield::Await(Box::new(move |resume| {
        promise_then(
            &promise,
            Box::new(move |outcome| resume(outcome.map(|value| Box::new(value) as AsyncGeneratorInput))),
        );
    }))
}

pub fn async_generator_input<T: 'static>(input: AsyncGeneratorInput) -> T {
    match input.downcast::<T>() {
        Ok(value) => *value,
        Err(_) => panic!("js-rust invariant: async generator resumed with a mistyped value"),
    }
}

pub fn async_generator_next<Y, R, N, T: HeapValue>(
    generator: &JsAsyncGenerator<Y, R, N>,
    value: N,
    convert: impl FnOnce(AsyncGeneratorStep<Y, R>) -> T + 'static,
) -> JsPromise<T>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    async_generator_enqueue(generator, AsyncGeneratorRequest::Next(value), convert)
}

/// `.return()` with an argument that is no promise.
pub fn async_generator_return<Y, R, N, T: HeapValue>(
    generator: &JsAsyncGenerator<Y, R, N>,
    value: Option<R>,
    convert: impl FnOnce(AsyncGeneratorStep<Y, R>) -> T + 'static,
) -> JsPromise<T>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    let value = AsyncGeneratorReturn::Value(value);
    async_generator_enqueue(generator, AsyncGeneratorRequest::Return(value), convert)
}

/// `.return(value)` for a value that may be a promise: `resolve` runs when the
/// generator gets to the request.
pub fn async_generator_return_awaited<Y, R, N, P: HeapValue, T: HeapValue>(
    generator: &JsAsyncGenerator<Y, R, N>,
    resolve: impl FnOnce() -> JsPromise<P> + 'static,
    settled: impl FnOnce(P) -> R + 'static,
    convert: impl FnOnce(AsyncGeneratorStep<Y, R>) -> T + 'static,
) -> JsPromise<T>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    let value = AsyncGeneratorReturn::Await(Box::new(move |resume| {
        let resolved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(resolve));
        let promise = resolved.unwrap_or_else(|payload| promise_rejected(caught_from_panic(payload)));
        promise_then(
            &promise,
            Box::new(move |outcome| {
                let convert = || outcome.map(settled);
                resume(
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(convert))
                        .unwrap_or_else(|payload| Err(caught_from_panic(payload))),
                );
            }),
        );
    }));
    async_generator_enqueue(generator, AsyncGeneratorRequest::Return(value), convert)
}

pub fn async_generator_throw<Y, R, N, T: HeapValue>(
    generator: &JsAsyncGenerator<Y, R, N>,
    reason: Caught,
    convert: impl FnOnce(AsyncGeneratorStep<Y, R>) -> T + 'static,
) -> JsPromise<T>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    async_generator_enqueue(generator, AsyncGeneratorRequest::Throw(reason), convert)
}

pub fn async_generator_ptr_eq<Y: Clone + 'static, R: Clone + 'static, N>(
    left: &JsAsyncGenerator<Y, R, N>,
    right: &JsAsyncGenerator<Y, R, N>,
) -> bool {
    left.identity() == right.identity()
}

/// The answer converts as it settles, so a consumer sees no extra turn.
fn async_generator_enqueue<Y, R, N, T: HeapValue>(
    generator: &JsAsyncGenerator<Y, R, N>,
    request: AsyncGeneratorRequest<N, R>,
    convert: impl FnOnce(AsyncGeneratorStep<Y, R>) -> T + 'static,
) -> JsPromise<T>
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    let promise = promise_new();
    let settled = promise.clone();
    async_generator_send(
        generator,
        request,
        Box::new(move |outcome| {
            let guard = settled.clone();
            promise_run_segment(&guard, move || {
                let _ = match outcome {
                    Ok(step) => promise_fulfill(&settled, convert(step)),
                    Err(reason) => promise_reject(&settled, reason),
                };
            });
        }),
    );
    promise
}

fn async_generator_send<Y, R, N>(
    generator: &JsAsyncGenerator<Y, R, N>,
    request: AsyncGeneratorRequest<N, R>,
    answer: AsyncGeneratorAnswer<Y, R>,
) where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    match &generator.0 {
        AsyncGeneratorHandle::Body(data) => {
            data.borrow_mut().queue.push_back((request, answer));
            async_generator_drain(data);
        }
        AsyncGeneratorHandle::View(view) => (view.send)(request, answer),
    }
}

/// Run queued requests until the body parks on an await or the queue empties. A
/// completed generator answers `next` with a done result, awaits the argument of
/// `return` and rejects `throw`, without running the body again.
fn async_generator_drain<Y, R, N>(generator: &Rc<RefCell<AsyncGeneratorData<Y, R, N>>>)
where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    loop {
        let (request, answer, done) = {
            let mut data = generator.borrow_mut();
            if data.running {
                return;
            }
            let Some((request, answer)) = data.queue.pop_front() else {
                return;
            };
            data.running = !data.done || matches!(request, AsyncGeneratorRequest::Return(_));
            (request, answer, data.done)
        };
        match request {
            AsyncGeneratorRequest::Next(_) if done => {
                answer(Ok(AsyncGeneratorStep::Returned(None)));
            }
            AsyncGeneratorRequest::Throw(reason) if done => answer(Err(reason)),
            AsyncGeneratorRequest::Next(value) => async_generator_command(
                generator,
                AsyncGeneratorDelegateRequest::Next(Box::new(value)),
                answer,
            ),
            AsyncGeneratorRequest::Throw(reason) => async_generator_command(
                generator,
                AsyncGeneratorDelegateRequest::Throw(reason),
                answer,
            ),
            AsyncGeneratorRequest::Return(value) => {
                async_generator_finish(generator, value, answer, done);
                return;
            }
        }
    }
}

/// `.return(value)`: the value is awaited where the generator stands, and only
/// then do the pending finally blocks run.
fn async_generator_finish<Y, R, N>(
    generator: &Rc<RefCell<AsyncGeneratorData<Y, R, N>>>,
    value: AsyncGeneratorReturn<R>,
    answer: AsyncGeneratorAnswer<Y, R>,
    done: bool,
) where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    let target = generator.clone();
    let settled = move |outcome: Result<Option<R>, Caught>| {
        if done {
            target.borrow_mut().running = false;
            answer(outcome.map(AsyncGeneratorStep::Returned));
        } else {
            let command = match outcome {
                Ok(value) => AsyncGeneratorDelegateRequest::Return(
                    value.map(|value| Box::new(value) as AsyncGeneratorInput),
                ),
                Err(reason) => AsyncGeneratorDelegateRequest::Throw(reason),
            };
            async_generator_command(&target, command, answer);
        }
        async_generator_drain(&target);
    };
    match value {
        AsyncGeneratorReturn::Value(value) => {
            timer_queue_microtask(Box::new(move || settled(Ok(value))));
        }
        AsyncGeneratorReturn::Await(subscribe) => {
            subscribe(Box::new(move |outcome| settled(outcome.map(Some))));
        }
    }
}

/// Hands one request to the delegate of a pending `yield*`, or to the body.
fn async_generator_command<Y, R, N>(
    generator: &Rc<RefCell<AsyncGeneratorData<Y, R, N>>>,
    command: AsyncGeneratorDelegateRequest,
    answer: AsyncGeneratorAnswer<Y, R>,
) where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    let delegate = generator.borrow().delegate.clone();
    if let Some(delegate) = delegate {
        let target = generator.clone();
        delegate(
            command,
            Box::new(move |outcome| {
                let command = match outcome {
                    AsyncGeneratorDelegated::Yielded(value) => {
                        async_generator_yielded(&target, value, answer);
                        async_generator_drain(&target);
                        return;
                    }
                    AsyncGeneratorDelegated::Finished(value) => GeneratorCommand::Next(value),
                    AsyncGeneratorDelegated::Returned(value) => {
                        GeneratorCommand::Return(value.map(async_generator_input))
                    }
                    AsyncGeneratorDelegated::Failed(reason) => GeneratorCommand::Throw(reason),
                };
                target.borrow_mut().delegate = None;
                async_generator_resume(&target, command, answer);
                async_generator_drain(&target);
            }),
        );
        return;
    }
    let command = match command {
        AsyncGeneratorDelegateRequest::Start => {
            unreachable!("a delegate starts right after its `yield*`")
        }
        AsyncGeneratorDelegateRequest::Next(value) => GeneratorCommand::Next(value),
        AsyncGeneratorDelegateRequest::Return(value) => {
            GeneratorCommand::Return(value.map(async_generator_input))
        }
        AsyncGeneratorDelegateRequest::Throw(reason) => GeneratorCommand::Throw(reason),
    };
    async_generator_resume(generator, command, answer);
}

fn async_generator_yielded<Y, R, N>(
    generator: &Rc<RefCell<AsyncGeneratorData<Y, R, N>>>,
    value: Y,
    answer: AsyncGeneratorAnswer<Y, R>,
) where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    generator.borrow_mut().running = false;
    answer(Ok(AsyncGeneratorStep::Yielded(value)));
}

fn async_generator_resume<Y, R, N>(
    generator: &Rc<RefCell<AsyncGeneratorData<Y, R, N>>>,
    command: GeneratorCommand<AsyncGeneratorInput, R>,
    answer: AsyncGeneratorAnswer<Y, R>,
) where
    Y: Clone + 'static,
    R: Clone + 'static,
    N: 'static,
{
    let body = generator.borrow().body.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match command {
        GeneratorCommand::Next(value) => generator_next(&body, value),
        GeneratorCommand::Return(value) => generator_return(&body, value),
        GeneratorCommand::Throw(reason) => generator_throw(&body, reason),
    }));
    let finished = match outcome {
        Ok(GeneratorStep::Yielded(AsyncGeneratorYield::Await(subscribe))) => {
            let parked = generator.clone();
            subscribe(Box::new(move |outcome| {
                let command = match outcome {
                    Ok(value) => GeneratorCommand::Next(value),
                    Err(reason) => GeneratorCommand::Throw(reason),
                };
                async_generator_resume(&parked, command, answer);
                async_generator_drain(&parked);
            }));
            return;
        }
        Ok(GeneratorStep::Yielded(AsyncGeneratorYield::Value(value))) => {
            let parked = generator.clone();
            timer_queue_microtask(Box::new(move || {
                async_generator_yielded(&parked, value, answer);
                async_generator_drain(&parked);
            }));
            return;
        }
        Ok(GeneratorStep::Yielded(AsyncGeneratorYield::Settled(value))) => {
            async_generator_yielded(generator, value, answer);
            return;
        }
        Ok(GeneratorStep::Yielded(AsyncGeneratorYield::Delegate(delegate))) => {
            generator.borrow_mut().delegate = Some(delegate);
            async_generator_command(generator, AsyncGeneratorDelegateRequest::Start, answer);
            return;
        }
        Ok(GeneratorStep::Returned(value)) => Ok(AsyncGeneratorStep::Returned(value)),
        Err(payload) => Err(caught_from_panic(payload)),
    };
    {
        let mut data = generator.borrow_mut();
        data.running = false;
        data.done = true;
    }
    answer(finished);
}
