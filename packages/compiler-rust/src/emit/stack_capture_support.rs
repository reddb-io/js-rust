// Store source frames at capture time. The formatting hook is selected on
// first read, and replacing the accessor preserves the observable cache.
fn native_capture_stack(target: NativeValue, exclude: NativeValue) {
    let exclude = match exclude {
        NativeValue::Callable(function) => function.with(native_callable_target_index)
            .and_then(native_stack_exclusion).or(Some("")),
        _ => None,
    };
    let limit = match native_stack_option("stackTraceLimit") {
        None => 10,
        Some(NativeValue::Number(n)) => n as usize,
        _ => 0,
    };
    let frames = runtime::source_stack_frames(exclude, limit);
    native_define_ordinary_accessor(
        target, NativeValue::String(runtime::string("stack")),
        NativeValue::StackGetter(std::rc::Rc::new(frames)), NativeValue::StackSetter,
        NativeValue::Boolean(false), NativeValue::Boolean(true),
    );
}

fn native_stack_store(target: &NativeValue, value: NativeValue) -> NativeValue {
    native_define_ordinary_data_descriptor(target, &runtime::string("stack"), runtime::DataDescriptor {
        value: Some(value.clone()), writable: Some(true), configurable: Some(true), enumerable: Some(false),
    });
    value
}

/// `None` when the construction site was not recorded: programs that only
/// read the stack of an erased value keep no source frames.
fn native_stack_format(
    target: NativeValue,
    frames: Option<&[runtime::SourceStackFrame]>,
) -> NativeValue {
    let result = if let Some(hook) = native_stack_option("prepareStackTrace")
        && native_value_is_function(&hook)
    {
        let sites = frames.unwrap_or_default().iter().map(|frame| {
            let site = native_ordinary_object_construct(Vec::new());
            let frame = std::rc::Rc::new(frame.clone());
            for method in ["getFileName", "getScriptNameOrSourceURL", "getLineNumber", "getColumnNumber",
                "getFunctionName", "getMethodName", "getTypeName", "getThis", "getFunction",
                "getEvalOrigin", "isEval", "isNative", "isAsync", "isConstructor", "isToplevel", "toString"] {
                native_define_ordinary_data_descriptor(&site, &runtime::string(method), runtime::DataDescriptor {
                    value: Some(NativeValue::FrameMethod(frame.clone(), method)), writable: Some(true),
                    enumerable: Some(false), configurable: Some(true),
                });
            }
            site
        }).collect();
        native_value_call_with_this(hook, NativeValue::Undefined,
            vec![target.clone(), NativeValue::Array(runtime::array_new(sites))], "Error.prepareStackTrace")
    } else {
        let mut text = native_value_string(native_error_prototype_to_string(target.clone())).to_string();
        match frames {
            Some(frames) => {
                for frame in frames {
                    text.push_str(&format!("\n    at {frame}"));
                }
            }
            None if matches!(native_stack_option("stackTraceLimit"), Some(NativeValue::Number(limit)) if limit < 1.0) => {}
            None => text.push_str("\n    at <anonymous>"),
        }
        NativeValue::String(runtime::string(&text))
    };
    native_stack_store(&target, result)
}

fn native_frame_method(frame: &runtime::SourceStackFrame, method: &str) -> NativeValue {
    match method {
        "getFileName" | "getScriptNameOrSourceURL" => NativeValue::String(runtime::string(frame.file)),
        "getLineNumber" => NativeValue::Number(frame.line as f64),
        "getColumnNumber" => NativeValue::Number(frame.column as f64),
        "getFunctionName" if !frame.name.is_empty() => NativeValue::String(runtime::string(frame.name)),
        "getFunctionName" | "getMethodName" | "getTypeName" => NativeValue::Null,
        "isEval" | "isNative" | "isAsync" | "isConstructor" => NativeValue::Boolean(false),
        "isToplevel" => NativeValue::Boolean(frame.name.is_empty()),
        "toString" => NativeValue::String(runtime::string(&frame.to_string())),
        _ => NativeValue::Undefined,
    }
}
