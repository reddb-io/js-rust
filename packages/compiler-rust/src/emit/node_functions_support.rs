// Functions of Node's builtin modules read as values: what a bundled
// `require("crypto")` hands to the code that calls it. The program's modules
// each bring the functions of their file in `node_functions`.
fn native_node_function(module: &str, member: &str) -> Option<NativeValue> {
    if NATIVE_NODE_GLOBALS.contains(&(module, member)) {
        return Some(native_value_get(native_global_object(), runtime::string(member)));
    }
    let (owner, name, ..) = NATIVE_NODE_FUNCTIONS
        .iter()
        .find(|(owner, name, ..)| *owner == module && *name == member)?;
    Some(NativeValue::Host(owner, name))
}

fn native_node_function_property(
    owner: &str,
    name: &str,
    key: &runtime::JsString,
) -> Option<NativeValue> {
    let (_, _, shown, length) = NATIVE_NODE_FUNCTIONS
        .iter()
        .find(|(module, member, ..)| *module == owner && *member == name)?;
    match key.well_formed_utf8()? {
        "name" => Some(NativeValue::String(runtime::string(shown))),
        "length" => Some(NativeValue::Number(*length)),
        _ => None,
    }
}

/// Call a promisified function whose callback receives more than one value,
/// or whose callback comes first. `None` leaves the usual convention.
fn native_promisified_call(target: &NativeValue, args: &[NativeValue]) -> Option<NativeValue> {
    let promise = runtime::promise_new();
    let callback = |fields: &str| {
        native_bind(
            NativeValue::Host("util.promisify", "settle"),
            vec![
                NativeValue::Undefined,
                NativeValue::Promise(promise.clone()),
                NativeValue::String(runtime::string(fields)),
            ],
        )
    };
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let mut forwarded = args.to_vec();
    match target {
        // setTimeout and setImmediate resolve with their last argument.
        NativeValue::WebConstructor(timer @ (111 | 113)) => {
            let delay = usize::from(*timer == 113);
            let mut call = vec![NativeValue::PromisifyCallback(promise.clone())];
            call.extend((delay == 1).then(|| argument(0)));
            call.extend([NativeValue::Undefined, argument(delay)]);
            native_value_call(target.clone(), call, "promisified timer");
        }
        NativeValue::Host("child_process", "exec" | "execFile") => {
            forwarded.push(callback("stdout,stderr"));
            let child = native_value_call(target.clone(), forwarded, "promisified function");
            native_promise_child(&promise, &child);
        }
        NativeValue::Host("dns", "lookup") => {
            forwarded.push(callback("address,family"));
            native_value_call(target.clone(), forwarded, "promisified function");
        }
        NativeValue::Host("fs", "read") => {
            forwarded.push(callback("bytesRead,buffer"));
            native_value_call(target.clone(), forwarded, "promisified function");
        }
        NativeValue::Host("fs", "writev") => {
            forwarded.push(callback("bytesWritten,buffers"));
            native_value_call(target.clone(), forwarded, "promisified function");
        }
        NativeValue::Host("fs", "write") => {
            forwarded.push(callback("bytesWritten,buffer"));
            native_value_call(target.clone(), forwarded, "promisified function");
        }
        NativeValue::Host("fs", "exists") => {
            forwarded.push(callback("="));
            native_value_call(target.clone(), forwarded, "promisified function");
        }
        _ => return None,
    }
    Some(NativeValue::Promise(promise))
}

/// The callback `native_promisified_call` passes: a promise, the names of the
/// callback's values, then what the callback received.
fn native_promisify_settle(args: Vec<NativeValue>) -> NativeValue {
    let mut args = args.into_iter();
    let (Some(NativeValue::Promise(promise)), Some(NativeValue::String(names))) =
        (args.next(), args.next())
    else {
        unreachable!("validated promisify callback");
    };
    let names = names.to_utf8_lossy();
    if names == "=" {
        let _ = runtime::promise_fulfill(&promise, args.next().unwrap_or(NativeValue::Undefined));
        return NativeValue::Undefined;
    }
    let error = args.next().unwrap_or(NativeValue::Undefined);
    // Only a callback with several values resolves with an object of them.
    if args.len() < 2 && matches!(error, NativeValue::Undefined | NativeValue::Null) {
        let _ = runtime::promise_fulfill(&promise, args.next().unwrap_or(NativeValue::Undefined));
        return NativeValue::Undefined;
    }
    let values = names
        .split(',')
        .map(|name| (runtime::string(name), args.next().unwrap_or(NativeValue::Undefined)))
        .collect::<Vec<_>>();
    if matches!(error, NativeValue::Undefined | NativeValue::Null) {
        let _ = runtime::promise_fulfill(&promise, native_literal_object(values));
        return NativeValue::Undefined;
    }
    // A failed command carries its output.
    if names.starts_with("stdout") {
        for (name, value) in values {
            native_value_set(error.clone(), name, value);
        }
    }
    let _ = runtime::promise_reject(&promise, runtime::caught_value(error));
    NativeValue::Undefined
}
