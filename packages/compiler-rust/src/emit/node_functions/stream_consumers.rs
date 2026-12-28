fn native_node_stream_consumers_call(name: &str, _: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let stream = args.into_iter().next().unwrap_or(NativeValue::Undefined);
    native_stream_consume(name, &stream)
}
