fn native_node_stream_promises_call(name: &str, _: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let promise = runtime::promise_new::<NativeValue>();
    let run = std::panic::AssertUnwindSafe(|| native_stream_promise(name, args, promise.clone()));
    if let Err(payload) = std::panic::catch_unwind(run) {
        runtime::promise_reject(&promise, runtime::caught_from_panic(payload));
    }
    NativeValue::Promise(promise)
}
