// `process.versions` names the components bundled with Node. A native binary has
// none of them except the compatibility version itself, so reading another one
// refuses instead of reporting it as absent. Names Node does not define, such
// as `bun` or `deno`, stay undefined.
const NATIVE_NODE_COMPONENTS: [&str; 26] = [
    "acorn", "ada", "amaro", "ares", "brotli", "cldr", "icu", "llhttp", "merve", "modules", "napi",
    "nbytes", "ncrypto", "nghttp2", "openssl", "simdjson", "simdutf", "sqlite", "tz", "undici",
    "unicode", "uv", "uvwasi", "v8", "zlib", "zstd",
];
thread_local! {
    static NATIVE_PROCESS_VERSIONS: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}
fn native_process_versions() -> NativeValue {
    if let Some(versions) = NATIVE_PROCESS_VERSIONS.with(|slot| slot.borrow().clone()) {
        return versions;
    }
    let versions = native_ordinary_object_construct(vec![]);
    native_define_ordinary_data_descriptor(
        &versions,
        &runtime::string("node"),
        runtime::DataDescriptor {
            value: Some(NativeValue::String(runtime::process_versions_node())),
            writable: Some(false),
            enumerable: Some(true),
            configurable: Some(true),
        },
    );
    for name in NATIVE_NODE_COMPONENTS {
        native_define_ordinary_getter(
            versions.clone(),
            NativeValue::String(runtime::string(name)),
            NativeValue::WebConstructor(NATIVE_UNPORTED_VERSION),
            NativeValue::Boolean(true),
            NativeValue::Boolean(true),
        );
    }
    NATIVE_PROCESS_VERSIONS.with(|slot| *slot.borrow_mut() = Some(versions.clone()));
    versions
}
