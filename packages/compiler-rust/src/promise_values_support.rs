// Promise payloads retain native owning values and use the shared Rust job queue.
impl runtime::HeapValue for NativeValue {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        self.trace_native(tracer);
    }
}
fn native_promise_resolved(value: NativeValue) -> runtime::JsPromise<NativeValue> {
    if let NativeValue::Promise(promise) = value {
        return promise;
    }
    if native_promise_primitive(&value) {
        return runtime::promise_resolved(value);
    }
    let promise = runtime::promise_new();
    let target = promise.clone();
    runtime::promise_run_segment(&promise, move || native_promise_settle(&target, value));
    promise
}
// An erased constructor (e.g. globalThis.Promise) uses the same ordered
// promise handles as the statically lowered Promise.all operation.
fn native_promise_all(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if !matches!(receiver, NativeValue::PromiseConstructor) {
        runtime::throw_type_error("Promise.all called on non-object".into());
    }
    let input = args.into_iter().next().unwrap_or(NativeValue::Undefined);
    let entries = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let values = if native_value_test(&input, "array") {
            native_array_from_dynamic(input)
        } else {
            native_value_iterable_drained(input)
        };
        runtime::array_values(&values)
            .into_iter()
            .map(|value| runtime::promise_to_handle(&native_promise_resolved(value)))
            .collect()
    }));
    NativeValue::Promise(match entries {
        Ok(entries) => runtime::promise_all_tuple(entries, |values| {
            NativeValue::Array(runtime::array_new(
                values.into_iter()
                    .map(|v| *v.downcast::<NativeValue>().expect("js-rust: erased Promise.all payload ABI"))
                    .collect(),
            ))
        }),
        Err(payload) => runtime::promise_rejected(runtime::caught_from_panic(payload)),
    })
}
fn native_promise_primitive(value: &NativeValue) -> bool {
    matches!(
        value,
        NativeValue::Undefined
            | NativeValue::Null
            | NativeValue::Boolean(_)
            | NativeValue::Number(_)
            | NativeValue::String(_)
            | NativeValue::BigInt(_)
            | NativeValue::Symbol(_)
    )
}
/// Resolves a promise the way its resolve function does: another promise is
/// adopted, the `then` of a thenable runs in its own job, and any other value
/// fulfills it.
fn native_promise_settle(target: &runtime::JsPromise<NativeValue>, value: NativeValue) {
    if let NativeValue::Promise(inner) = &value {
        if runtime::promise_view_identity(inner) == runtime::promise_view_identity(target) {
            runtime::throw_type_error(
                "Chaining cycle detected for promise #<Promise>".into(),
            );
        }
        runtime::promise_adopt_return(target, inner, |value| value);
        return;
    }
    if !native_promise_primitive(&value) {
        let then = native_value_get(value.clone(), "then".into());
        if native_value_test(&then, "function") {
            let target = target.clone();
            runtime::timer_queue_microtask(Box::new(move || {
                let guard = target.clone();
                runtime::promise_run_segment(&guard, move || {
                    let _ = native_value_call_with_this(
                        then,
                        value,
                        vec![
                            NativeValue::PromiseResolve(target.clone()),
                            NativeValue::PromiseReject(target),
                        ],
                        "then",
                    );
                });
            }));
            return;
        }
    }
    let _ = runtime::promise_fulfill(target, value);
}
fn native_promise_plain(value: &NativeValue) {
    if matches!(value, NativeValue::Undefined | NativeValue::Null) {
        return;
    }
    let then = native_value_get(value.clone(), "then".into());
    if native_value_test(&then, "function") {
        runtime::throw_type_error("js-rust: native thenable assimilation is not ported".into());
    }
}
fn native_promise_then(
    source: runtime::JsPromise<NativeValue>,
    args: Vec<NativeValue>,
) -> runtime::JsPromise<NativeValue> {

    let callback = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let rejected = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    let target = runtime::promise_new();
    let result = target.clone();
    runtime::promise_then(
        &source,
        Box::new(move |outcome| {
            let destination = target.clone();
            runtime::promise_run_segment(&destination, move || {
                let (callback, value) = match outcome {
                    Err(reason) if !native_value_test(&rejected, "function") => {
                        let _ = runtime::promise_reject(&target, reason);
                        return;
                    }
                    Err(reason) => (rejected, native_caught(reason)),
                    Ok(value) => (callback, value),
                };
                {
                    let value = if native_value_test(&callback, "function") {
                        native_value_call(callback, vec![value], "Promise reaction")
                    } else {
                        value
                    };
                    native_promise_settle(&target, value);
                }
            });
        }),
    );
    result
}

fn native_promise_settle_original(
    target: &runtime::JsPromise<NativeValue>,
    outcome: Result<NativeValue, runtime::Caught>,
) {
    match outcome {
        Ok(value) => {
            let _ = runtime::promise_fulfill(target, value);
        }
        Err(reason) => {
            let _ = runtime::promise_reject(target, reason);
        }
    }
}

fn native_promise_finally(
    source: runtime::JsPromise<NativeValue>,
    args: Vec<NativeValue>,
) -> runtime::JsPromise<NativeValue> {

    let callback = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let target = runtime::promise_new();
    let result = target.clone();
    runtime::promise_then(
        &source,
        Box::new(move |outcome| {
            let destination = target.clone();
            runtime::promise_run_segment(&destination, move || {
                if !native_value_test(&callback, "function") {
                    native_promise_settle_original(&target, outcome);
                    return;
                }
                let cleanup = native_value_call(callback, vec![], "Promise finally reaction");
                let inner = native_promise_resolved(cleanup);
                if runtime::promise_view_identity(&inner)
                    == runtime::promise_view_identity(&target)
                {
                    runtime::throw_type_error(
                        "Chaining cycle detected for promise #<Promise>".into(),
                    );
                }
                let settled = runtime::promise_new();
                let continuation = settled.clone();
                runtime::promise_then(
                    &inner,
                    Box::new(move |cleanup_outcome| match cleanup_outcome {
                        Ok(_) => native_promise_settle_original(&continuation, outcome),
                        Err(reason) => {
                            let _ = runtime::promise_reject(&continuation, reason);
                        }
                    }),
                );
                runtime::promise_adopt_return(&target, &settled, |value| value);
            });
        }),
    );
    result
}
