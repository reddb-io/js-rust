fn native_node_util_call(_: &str, _: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    native_util_deprecate(argument(0), argument(1), argument(2))
}
