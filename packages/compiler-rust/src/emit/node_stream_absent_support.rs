// A program without stream classes cannot contain a native Node stream.
fn native_stream_host_call(owner: &'static str, name: &'static str, _: NativeValue, _: Vec<NativeValue>) -> NativeValue {
    match (owner, name) {
        ("internal/streams", "nop") => NativeValue::Undefined,
        _ => native_host_unported(owner, name),
    }
}
fn native_stream_property(_: &NativeValue, _: &runtime::JsString) -> Option<NativeValue> {
    None
}
fn native_stream_property_set(_: &NativeValue, _: &runtime::JsString, _: &NativeValue) -> bool {
    false
}
fn native_stream_symbol(_: &NativeValue, _: &runtime::JsSymbol) -> Option<NativeValue> {
    None
}
fn native_stream_prototype(_: &str) -> Option<NativeValue> {
    None
}
fn native_stream_static(_: &str, _: &runtime::JsString) -> Option<NativeValue> {
    None
}
fn native_clear_stream_prototypes() {}
fn native_is_stream_prototype(_: &NativeValue) -> bool {
    false
}
fn native_node_stream_finished(_: &NativeValue, _: &NativeValue, _: NativeValue) -> NativeValue {
    NativeValue::Undefined
}
fn native_value_has_writable_state(_: &NativeValue) -> bool {
    false
}
fn native_value_has_stream_state(_: &NativeValue) -> bool {
    false
}
fn native_stream_query(_: &str, _: &NativeValue) -> NativeValue {
    NativeValue::Null
}
fn node_stream_listener_added(_: &NativeValue, _: &runtime::JsString) {}
fn node_stream_listener_removed(_: &NativeValue, _: &runtime::JsString) {}
fn node_stream_listeners_cleared(_: &NativeValue, _: Option<&runtime::JsString>) {}
fn native_stream_high_water_mark(object_mode: bool, _: Option<f64>) -> f64 {
    if object_mode { 16.0 } else { 65536.0 }
}
fn native_stream_pipeline(_: Vec<NativeValue>) -> NativeValue {
    native_host_unported("stream", "pipeline")
}
fn native_stream_destroy(_: &NativeValue, _: NativeValue) {
    native_host_unported("stream", "destroy")
}
fn native_stream_add_abort_signal(_: NativeValue, _: NativeValue) -> NativeValue {
    native_host_unported("stream", "add_abort_signal")
}
fn native_stream_promise(_: &str, _: Vec<NativeValue>, _: runtime::JsPromise<NativeValue>) {
    native_host_unported("stream", "promise")
}
fn native_file_stream(kind: &'static str, _: Vec<NativeValue>) -> NativeValue {
    native_host_unported("fs", kind)
}
fn native_zlib_stream(kind: &'static str, _: Vec<NativeValue>) -> NativeValue {
    native_host_unported("zlib", kind)
}
fn native_stream_consume(_: &str, _: &NativeValue) -> NativeValue {
    native_host_unported("stream", "consume")
}
