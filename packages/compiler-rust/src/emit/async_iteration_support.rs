// The async iterator protocol, over async iterators and over the ordinary
// iterables that `for await` and an async `yield*` accept in their place.

/// Reads `done` and `value` from what an iterator method answered.
fn native_iterator_step(step: NativeValue) -> (NativeValue, bool) {
    if native_promise_primitive(&step) {
        let step = match &step {
            NativeValue::Symbol(_) => "Symbol()".into(),
            step => native_value_string(step.clone()).to_utf8_lossy().to_string(),
        };
        runtime::throw_type_error(format!("Iterator result {step} is not an object"));
    }
    let done = native_value_test(&native_value_get(step.clone(), "done".into()), "truthy");
    (native_value_get(step, "value".into()), done)
}

/// One protocol call. An ordinary iterator's item is awaited on the way, and a
/// rejected one closes it. `None` means the iterator lacks an optional method.
fn native_async_iterator_call(
    iterator: &NativeValue,
    synchronous: bool,
    method: &'static str,
    args: Vec<NativeValue>,
) -> Option<runtime::JsPromise<NativeValue>> {
    let function = native_value_method(iterator.clone(), method);
    if method != "next" && native_value_test(&function, "nullish") {
        return None;
    }
    let iterator = iterator.clone();
    if !synchronous {
        return Some(native_promise_resolved(native_value_invoke(
            iterator, function, method, args, method,
        )));
    }
    let result = runtime::promise_new();
    let target = result.clone();
    runtime::promise_run_segment(&result, move || {
        let step = native_value_invoke(iterator.clone(), function, method, args, method);
        let (value, done) = native_iterator_step(step);
        runtime::promise_then(
            &native_promise_resolved(value),
            Box::new(move |outcome| {
                let _ = match outcome {
                    Ok(value) => {
                        runtime::promise_fulfill(&target, native_iterator_result(value, done))
                    }
                    Err(reason) => {
                        if !done && method != "return" {
                            native_iterator_abandon(iterator);
                        }
                        runtime::promise_reject(&target, reason)
                    }
                };
            }),
        );
    });
    Some(result)
}

/// Closes an ordinary iterator for a failure that outranks its own.
fn native_iterator_abandon(iterator: NativeValue) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let function = native_value_method(iterator.clone(), "return");
        if !native_value_test(&function, "nullish") {
            native_value_invoke(iterator, function, "return", Vec::new(), "return");
        }
    }))
    .map_err(runtime::caught_from_panic);
}

fn native_async_iterator_next(
    iterator: &NativeValue,
    synchronous: bool,
) -> runtime::JsPromise<NativeValue> {
    native_async_iterator_call(iterator, synchronous, "next", Vec::new())
        .expect("next is not optional")
}

fn native_async_iterator_close(
    iterator: &NativeValue,
    synchronous: bool,
) -> runtime::JsPromise<NativeValue> {
    native_async_iterator_call(iterator, synchronous, "return", Vec::new())
        .unwrap_or_else(|| runtime::promise_resolved(NativeValue::Undefined))
}

/// `yield*` in an async generator: the iterator answers every request of the
/// generator, through its own `next`, `return` and `throw`, until it is done.
fn native_async_delegate<Y: 'static, R: 'static, N: 'static>(
    source: NativeValue,
    yielded: fn(NativeValue) -> Y,
    returned: fn(NativeValue) -> R,
    returning: fn(R) -> NativeValue,
    resumed: fn(N) -> NativeValue,
) -> runtime::AsyncGeneratorDelegate<Y> {
    use runtime::{AsyncGeneratorDelegateRequest as Request, AsyncGeneratorDelegated as Delegated};
    let synchronous = native_value_for_await_sync(&source);
    let iterator = native_value_for_await_iterator(source);
    std::rc::Rc::new(move |request, resume| {
        let (method, argument) = match request {
            Request::Start => ("next", NativeValue::Undefined),
            Request::Next(value) => ("next", resumed(runtime::async_generator_input(value))),
            Request::Return(None) => ("return", NativeValue::Undefined),
            Request::Return(Some(value)) => {
                ("return", returning(runtime::async_generator_input(value)))
            }
            Request::Throw(reason) => ("throw", native_caught(reason)),
        };
        let call = |method, args| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                native_async_iterator_call(&iterator, synchronous, method, args)
            }))
            .map_err(runtime::caught_from_panic)
        };
        let answer = match call(method, vec![argument.clone()]) {
            Err(reason) => return resume(Delegated::Failed(reason)),
            Ok(Some(answer)) => answer,
            Ok(None) if method == "return" => {
                return runtime::promise_then(
                    &native_promise_resolved(argument),
                    Box::new(move |outcome| {
                        resume(match outcome {
                            Ok(value) => Delegated::Returned(Some(Box::new(returned(value)))),
                            Err(reason) => Delegated::Failed(reason),
                        });
                    }),
                );
            }
            Ok(None) => {
                let failure = move || {
                    let message = "The iterator does not provide a 'throw' method.";
                    Delegated::Failed(runtime::caught_value(runtime::error_new(
                        "TypeError",
                        runtime::string(message),
                    )))
                };
                return match call("return", Vec::new()) {
                    Err(reason) => resume(Delegated::Failed(reason)),
                    Ok(None) => resume(failure()),
                    Ok(Some(closed)) => runtime::promise_then(
                        &closed,
                        Box::new(move |outcome| {
                            resume(match outcome {
                                Ok(_) => failure(),
                                Err(reason) => Delegated::Failed(reason),
                            });
                        }),
                    ),
                };
            }
        };
        runtime::promise_then(
            &answer,
            Box::new(move |outcome| {
                let step = outcome.and_then(|step| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let (value, done) = native_iterator_step(step);
                        if !done {
                            Delegated::Yielded(yielded(value))
                        } else if method == "return" {
                            Delegated::Returned(Some(Box::new(returned(value))))
                        } else {
                            Delegated::Finished(Box::new(value))
                        }
                    }))
                    .map_err(runtime::caught_from_panic)
                });
                resume(step.unwrap_or_else(Delegated::Failed));
            }),
        );
    })
}
