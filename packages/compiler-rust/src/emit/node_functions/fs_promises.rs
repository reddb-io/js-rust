fn native_node_fs_promises_call(
    name: &str,
    _: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    let operation = name.to_owned();
    if name == "readdir" && native_value_test(&native_fs_option(args.get(1), "recursive"), "truthy") {
        native_host_unported("fs/promises", "readdir with the option recursive");
    }
    // Unlike the callback forms, a wrong argument rejects the promise.
    NativeValue::Promise(runtime::promise_from_sync(move || {
        native_fs_operation(&operation, &args)
            .into_iter()
            .next()
            .unwrap_or(NativeValue::Undefined)
    }))
}
