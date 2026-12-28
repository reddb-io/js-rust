fn native_value_is_error(value: &NativeValue) -> bool {
    matches!(value, NativeValue::Instance(object) if object.with(|data| data.error.is_some()))
}

/// A property no class of an instance declares. Errors own a `stack`, which
/// is formatted when it is first read.
fn native_instance_missing(
    object: &runtime::Gc<NativeInstance>,
    key: &runtime::JsString,
) -> NativeValue {
    if key == "stack" && object.with(|data| data.error.is_some()) {
        let frames = runtime::error_captured_frames(object);
        return native_stack_format(NativeValue::Instance(object.clone()), frames.as_deref());
    }
    native_stream_property(&NativeValue::Instance(object.clone()), key)
        .unwrap_or_else(|| native_value_missing(key))
}
