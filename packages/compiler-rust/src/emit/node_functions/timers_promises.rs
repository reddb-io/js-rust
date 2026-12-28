fn native_node_timers_promises_call(
    name: &str,
    _: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    let timer = if name == "setTimeout" { 113 } else { 111 };
    let options = args.get(usize::from(timer == 113) + 1);
    for option in ["signal", "ref"] {
        if !matches!(native_fs_option(options, option), NativeValue::Undefined) {
            native_host_unported("timers/promises", &format!("{name} with the option {option}"));
        }
    }
    native_promisified_call(&NativeValue::WebConstructor(timer), &args)
        .expect("a timer has a promise form")
}
