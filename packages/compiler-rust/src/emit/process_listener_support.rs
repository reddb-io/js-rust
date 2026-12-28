/// Lifecycle and signal listeners registered on the process object itself.
/// Every other event uses the ordinary emitter registry.
fn native_process_listener(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> {
    let NativeValue::Object(object) = recv else { return None };
    if !NATIVE_PROCESS.with(|slot| slot.borrow().as_ref().is_some_and(|process| process.ptr_eq(object))) {
        return None;
    }
    let Some(NativeValue::String(event)) = args.first() else { return None };
    let event = event.to_utf8_lossy().to_owned();
    let signal = event.starts_with("SIG");
    let lifecycle = matches!(event.as_str(), "exit" | "beforeExit" | "uncaughtException" | "uncaughtExceptionMonitor"
        | "unhandledRejection" | "rejectionHandled" | "message" | "disconnect");
    if !signal && !lifecycle {
        return None;
    }
    let refuse = || -> ! {
        runtime::throw_error_code(format!("js-rust: process.{method}({event:?}) on the process object is not ported"), "JSR1031")
    };
    let removing = matches!(method, "off" | "removeListener");
    let once = method == "once";
    if !removing && !once && !matches!(method, "on" | "addListener") {
        if method == "listenerCount" || method == "emit" || method == "listeners" || method == "removeAllListeners"
            || method.starts_with("prepend") {
            refuse();
        }
        return None;
    }
    let listener = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&listener) {
        runtime::throw_type_error_code(
            format!(
                "The \"listener\" argument must be of type function. Received {}",
                native_util_inherits_received(&listener)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
    if signal {
        let number = runtime::process_signal_number(&runtime::string(&event));
        let Some(identity) = native_function_properties(&listener).map(|store| store.identity()) else { refuse() };
        if removing {
            runtime::process_signal_off(number, identity);
        } else {
            let argument = NativeValue::String(runtime::string(&event));
            runtime::process_signal_on(number, identity, std::rc::Rc::new(move || {
                let _ = native_value_call(
                    listener.clone(),
                    vec![argument.clone(), NativeValue::Number(number)],
                    "process signal listener",
                );
            }), once);
        }
        return Some(recv.clone());
    }
    // The program's root only consults these lists when it registers such a
    // listener directly.
    if !removing && !NATIVE_UNCAUGHT_DISPATCH && event.starts_with("uncaught") {
        refuse();
    }
    match (event.as_str(), removing) {
        ("exit", false) => native_process_on_exit(listener),
        ("exit", true) => native_process_off_exit(listener),
        ("uncaughtExceptionMonitor", true) => native_process_off_uncaught_monitor(listener),
        ("uncaughtException", true) => native_process_off_uncaught_exception(listener),
        ("unhandledRejection", true) => native_process_off_unhandled_rejection(listener),
        ("uncaughtExceptionMonitor", false) if !once => native_process_on_uncaught_monitor(listener),
        ("uncaughtException", false) if !once => native_process_on_uncaught_exception(listener),
        ("unhandledRejection", false) if !once => native_process_on_unhandled_rejection(listener),
        _ => refuse(),
    }
    Some(recv.clone())
}
