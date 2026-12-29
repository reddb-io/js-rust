// `util.inherits(ctor, superCtor)`: Object.setPrototypeOf(ctor.prototype,
// superCtor.prototype) plus a non-enumerable `ctor.super_`, for ordinary
// function constructors. A native class (stream.Readable, EventEmitter...)
// has no materialized prototype object to link, so inheriting from one
// throws JSR1031.
fn native_util_inherits_received(value: &NativeValue) -> String {
    match value {
        NativeValue::Undefined => "undefined".into(),
        NativeValue::Null => "null".into(),
        NativeValue::Number(number) => format!("type number ({})", js_string_number(*number)),
        NativeValue::Boolean(flag) => format!("type boolean ({flag})"),
        NativeValue::String(text) => {
            let text = text.to_utf8_lossy().to_string();
            let shown = if text.chars().count() > 28 {
                format!("{}...", text.chars().take(25).collect::<String>())
            } else {
                text
            };
            if shown.contains("'") {
                format!("type string ({shown:?})")
            } else {
                format!("type string ('{shown}')")
            }
        }
        function if native_value_is_function(function) => {
            let name = native_value_get(function.clone(), runtime::string("name"));
            format!("function {}", native_value_string(name))
        }
        object if native_value_test(object, "objectInstance") => {
            let constructor = native_value_get(object.clone(), runtime::string("constructor"));
            if native_value_is_function(&constructor)
                && let NativeValue::String(name) = native_value_get(constructor, runtime::string("name"))
                && !name.is_empty()
            {
                format!("an instance of {name}")
            } else {
                native_value_inspect(object.clone())
            }
        }
        other => format!("type {}", native_value_inspect(other.clone())),
    }
}

// `util.deprecate(fn, message, code)`: the wrapper forwards `this` and the
// arguments; its first call (once per code) reports a DeprecationWarning on
// the next tick, like process.emitWarning.
thread_local! {
    static NATIVE_DEPRECATION_CODES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn native_util_deprecate_message(target: NativeValue, message: NativeValue) -> NativeValue {
    native_util_deprecate(target, message, NativeValue::Undefined)
}
fn native_util_deprecate(target: NativeValue, message: NativeValue, code: NativeValue) -> NativeValue {
    // Node 24 links the wrapper's prototype to `fn` without validating it: a
    // primitive fails there with V8's TypeError (no code).
    if matches!(target, NativeValue::Undefined | NativeValue::Boolean(_) | NativeValue::Number(_) | NativeValue::String(_) | NativeValue::BigInt(_)) {
        runtime::throw_type_error(format!("Object prototype may only be an Object or null: {}", native_value_string(target)));
    }
    if !native_value_is_function(&target) && !matches!(target, NativeValue::Null) {
        runtime::throw_error_code("js-rust JSR1031: util.deprecate of a non-function object is not ported".into(), "JSR1031");
    }
    NativeValue::Deprecated(runtime::array_new(vec![target, message, code, NativeValue::Boolean(false)]))
}
fn native_deprecated_call(state: runtime::JsArray<NativeValue>, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let parts = runtime::array_values(&state);
    let (target, message, code, warned) = (parts[0].clone(), parts[1].clone(), parts[2].clone(), parts[3].clone());
    if !matches!(warned, NativeValue::Boolean(true)) {
        runtime::array_splice_with_items(&state, 3.0, 1.0, vec![NativeValue::Boolean(true)]);
        let code = match code {
            NativeValue::Undefined => None,
            other => Some(native_value_string(other).to_utf8_lossy().to_owned()),
        };
        let first = code.as_ref().is_none_or(|code| NATIVE_DEPRECATION_CODES.with(|codes| {
            let mut codes = codes.borrow_mut();
            if codes.contains(code) {
                false
            } else {
                codes.push(code.clone());
                true
            }
        }));
        if first {
            let message = native_value_string(message);
            runtime::process_next_tick(Box::new(move || {
                let code = code.map(|code| runtime::string(&code));
                runtime::process_warning_report(&runtime::string("DeprecationWarning"), &message, code.as_ref(), None);
            }));
        }
    }
    native_value_call_with_this(target, receiver, args, "deprecated")
}

fn native_util_inherits(ctor: NativeValue, super_ctor: NativeValue) -> NativeValue {
    for (name, value) in [("ctor", &ctor), ("superCtor", &super_ctor)] {
        if matches!(value, NativeValue::Undefined | NativeValue::Null) {
            runtime::throw_type_error_code(
                format!(
                    "The \"{name}\" argument must be of type function. Received {}",
                    native_util_inherits_received(value)
                ),
                "ERR_INVALID_ARG_TYPE",
            );
        }
    }
    // `inherits(SonicBoom, require('events'))` (sonic-boom): the events module
    // object stands for EventEmitter (`require('events') === EventEmitter` in
    // Node). EventEmitter's prototype is the shared ordinary-emitter prototype,
    // so objects linked to it behave as emitters.
    let emitter_prototype = {
        let direct = native_value_get(super_ctor.clone(), runtime::string("prototype"));
        let candidate = if matches!(direct, NativeValue::Undefined)
            && matches!(super_ctor, NativeValue::Object(_))
        {
            let class = native_value_get(super_ctor.clone(), runtime::string("EventEmitter"));
            if matches!(class, NativeValue::Undefined) {
                direct
            } else {
                native_value_get(class, runtime::string("prototype"))
            }
        } else {
            direct
        };
        let stream = || matches!(&candidate, NativeValue::Object(_)) && native_is_stream_prototype(&candidate);
        (matches!(&candidate, NativeValue::Object(object) if native_is_event_emitter_prototype_value(object))
            || (native_value_is_builtin_class(&super_ctor) && stream()))
            .then_some(candidate)
    };
    if emitter_prototype.is_none()
        && (native_value_is_builtin_class(&super_ctor)
            || (native_function_properties(&super_ctor).is_none() && native_value_is_function(&super_ctor)))
    {
        runtime::throw_error_code(
            "js-rust: util.inherits from a native class is not ported".into(),
            "JSR1031",
        );
    }
    let super_prototype = emitter_prototype
        .unwrap_or_else(|| native_value_get(super_ctor.clone(), runtime::string("prototype")));
    let NativeValue::Object(_) = super_prototype else {
        if matches!(super_prototype, NativeValue::Undefined) {
            runtime::throw_type_error_code(
                "The \"superCtor.prototype\" property must be of type object. Received undefined".into(),
                "ERR_INVALID_ARG_TYPE",
            );
        }
        runtime::throw_type_error(format!(
            "Object prototype may only be an Object or null: {}",
            native_value_string(super_prototype)
        ));
    };
    native_define_ordinary_data_descriptor(&ctor, &runtime::string("super_"), runtime::DataDescriptor {
        value: Some(super_ctor),
        writable: Some(true),
        enumerable: Some(false),
        configurable: Some(true),
    });
    let NativeValue::Object(prototype) = native_function_prototype(ctor) else {
        runtime::throw_error_code(
            "js-rust: util.inherits on a constructor without an ordinary prototype is not ported".into(),
            "JSR1031",
        );
    };
    native_set_object_prototype(NativeValue::Object(prototype), super_prototype);
    NativeValue::Undefined
}

// Match the CSI and OSC sequences recognized by Node's util module.
fn native_strip_vt_control_characters(text: &runtime::JsString) -> runtime::JsString {
    let pattern = concat!(
        r"[\u001B\u009B][[\]()#;?]*",
        r"(?:(?:(?:(?:;[-a-zA-Z\d/#&.:=?%@~_]+)*|[a-zA-Z\d]+(?:;[-a-zA-Z\d/#&.:=?%@~_]*)*)?",
        r"(?:\u0007|\u001B\u005C|\u009C))|(?:(?:\d{1,4}(?:;\d{0,4})*)?[\dA-PR-TZcf-nq-uy=><~]))"
    );
    runtime::regex_replace(text, &runtime::regex_new(pattern, "g"), &runtime::string(""))
}
