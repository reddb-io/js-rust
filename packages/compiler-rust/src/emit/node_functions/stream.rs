fn native_node_stream_call(name: &str, _: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    match name {
        "pipeline" => native_stream_pipeline(args),
        "finished" => native_stream_finished(args),
        "addAbortSignal" => native_stream_add_abort_signal(argument(0), argument(1)),
        "destroy" => {
            native_stream_destroy(&argument(0), argument(1));
            NativeValue::Undefined
        }
        "getDefaultHighWaterMark" => {
            NativeValue::Number(native_stream_high_water_mark(native_value_test(&argument(0), "truthy"), None))
        }
        "setDefaultHighWaterMark" => match argument(1) {
            NativeValue::Number(mark) if mark >= 0.0 && mark.fract() == 0.0 => {
                native_stream_high_water_mark(native_value_test(&argument(0), "truthy"), Some(mark));
                NativeValue::Undefined
            }
            other => runtime::throw_type_error_code(
                format!(
                    "The \"value\" argument must be of type number. Received {}",
                    native_util_inherits_received(&other)
                ),
                "ERR_INVALID_ARG_TYPE",
            ),
        },
        _ => match (&argument(0), name) {
            (NativeValue::WebBytesStream(stream), "isDisturbed") => {
                NativeValue::Boolean(runtime::web_stream_disturbed(stream))
            }
            (NativeValue::WebBytesStream(stream), "isErrored") => {
                NativeValue::Boolean(runtime::web_stream_errored(stream))
            }
            (NativeValue::WebBytesStream(stream), "isReadable") => {
                NativeValue::Boolean(runtime::web_stream_readable(stream))
            }
            (stream, name) => native_stream_query(name, stream),
        },
    }
}
