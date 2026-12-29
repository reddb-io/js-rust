/// `(file[, args][, options])`, where a missing list leaves the options second.
fn native_child_arguments(
    args: &[NativeValue],
) -> (runtime::JsString, Vec<runtime::JsString>, NativeValue) {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let file = match argument(0) {
        NativeValue::String(file) if file.is_empty() => runtime::throw_type_error_code(
            "The argument 'file' cannot be empty. Received ''".into(),
            "ERR_INVALID_ARG_VALUE",
        ),
        NativeValue::String(file) => file,
        value => native_fs_invalid("file", "of type string", &value),
    };
    let nullish = |value: &NativeValue| matches!(value, NativeValue::Undefined | NativeValue::Null);
    let (list, options) = match argument(1) {
        list if native_value_is_array(&list) => {
            let list = native_value_apply_arguments(&list);
            (list.into_iter().map(native_value_string).collect(), argument(2))
        }
        value if nullish(&value) => (Vec::new(), argument(2)),
        options if native_value_test(&options, "objectInstance") => (Vec::new(), options),
        value => native_fs_invalid("args", "of type object", &value),
    };
    let options = match options {
        NativeValue::Undefined => native_literal_object(Vec::new()),
        options if native_value_test(&options, "objectInstance") => options,
        value => native_fs_invalid("options", "of type object", &value),
    };
    (file, list, options)
}

/// `execSync` and `execFileSync`: the output of a command that has to succeed.
fn native_exec_sync(name: &str, args: &[NativeValue]) -> NativeValue {
    let shell = name == "execSync";
    let (file, list, options) = if shell {
        let options = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
        let command = args.first().cloned().unwrap_or(NativeValue::Undefined);
        if !matches!(command, NativeValue::String(_)) {
            native_fs_invalid("command", "of type string", &command);
        }
        native_child_arguments(&[command, NativeValue::Undefined, options])
    } else {
        native_child_arguments(args)
    };
    let named = |options: &NativeValue, name: &str| {
        native_value_get(options.clone(), runtime::string(name))
    };
    let options = if shell && !matches!(named(&options, "shell"), NativeValue::String(_)) {
        let mut entries = native_value_own_keys(&options)
            .into_iter()
            .filter(|key| key != "shell")
            .map(|key| (key.clone(), native_value_get(options.clone(), key)))
            .collect::<Vec<_>>();
        entries.push((runtime::string("shell"), NativeValue::Boolean(true)));
        native_literal_object(entries)
    } else {
        options
    };
    let inherits_stderr = !native_value_test(&named(&options, "stdio"), "truthy");
    let result = native_spawn_sync_utf8(file.clone(), runtime::array_new(list.clone()), options);
    let stderr = named(&result, "stderr");
    let printed = match &stderr {
        NativeValue::String(text) => {
            Some(runtime::buffer_from_string(text, &runtime::string("utf8")))
        }
        value => native_file_handle_bytes(value.clone()),
    };
    if inherits_stderr && let Some(bytes) = &printed {
        let length = runtime::bytes_len(bytes);
        if length > 0.0 {
            runtime::fs_write_sync(2.0, bytes, 0.0, length, f64::NAN);
        }
    }
    let failure = match named(&result, "error") {
        NativeValue::Undefined => {
            if matches!(named(&result, "status"), NativeValue::Number(0.0)) {
                return named(&result, "stdout");
            }
            let mut message = format!("Command failed: {}", file.to_utf8_lossy());
            for argument in list {
                message.push(' ');
                message.push_str(&argument.to_utf8_lossy());
            }
            if printed.as_ref().is_some_and(|bytes| runtime::bytes_len(bytes) > 0.0) {
                let text = match &stderr {
                    NativeValue::String(text) => text.clone(),
                    stderr => native_value_string(stderr.clone()),
                };
                message.push('\n');
                message.push_str(&text.to_utf8_lossy());
            }
            native_caught(runtime::caught_value(runtime::error_new(
                "Error",
                runtime::string(&message),
            )))
        }
        error => error,
    };
    for key in native_value_own_keys(&result) {
        let value = native_value_get(result.clone(), key.clone());
        native_value_set(failure.clone(), key, value);
    }
    runtime::throw_value(failure)
}

fn native_node_child_process_call(
    name: &str,
    _: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    match name {
        "exec" | "execFile" => {
            native_box_child(native_exec_callback(runtime::array_new(args), name == "exec"))
        }
        "spawn" => {
            let (file, list, options) = native_child_arguments(&args);
            native_box_child(native_child_spawn(file, runtime::array_new(list), options))
        }
        "spawnSync" => {
            let (file, list, options) = native_child_arguments(&args);
            native_spawn_sync_utf8(file, runtime::array_new(list), options)
        }
        _ => native_exec_sync(name, &args),
    }
}
