//! Byte factory dispatch reads original owning arrays, tuples and data records.
use super::*;
use std::fmt::Write;

/// Buffer.prototype's per-encoding write internals.
const BUFFER_INTERNAL_WRITES: [&str; 8] = [
    "utf8Write",
    "ucs2Write",
    "latin1Write",
    "asciiWrite",
    "hexWrite",
    "base64Write",
    "base64urlWrite",
    "write",
];

pub(super) fn definitions(module: &Emission<'_>, out: &mut String) {
    let mut used = module.buffer_objects;
    module.visit_expressions(&mut |expr| {
        used |= matches!(expr, Expr::LibCall { r#fn, .. } if matches!(r#fn.as_str(), "buffer.fromDyn" | "buffer.byteLenDyn"));
        used |= matches!(expr, Expr::BytesIntrinsic { method, .. } if method == "writeString");
        // `buf.utf8Write(...)` through an erased receiver (ssh2's protocol).
        used |= matches!(expr, Expr::DynInvoke { method, .. } if BUFFER_INTERNAL_WRITES.contains(&method.as_str()));
    });
    // The global object carries `Buffer` only when the constructor's storage is
    // released at exit, which is what `buffer_objects` tracks.
    out.push_str(if module.buffer_objects {
        "fn native_install_buffer_global(global: &NativeValue) { native_install_global(global, \"Buffer\", native_buffer_constructor_value(), false); }\n"
    } else {
        "fn native_install_buffer_global(_global: &NativeValue) {}\n"
    });
    if !used {
        // No Buffer value is ever materialized; the dispatch arms are inert.
        out.push_str("fn native_buffer_static_call(_index: u8, _args: Vec<NativeValue>) -> NativeValue { unreachable!(\"Buffer values are not materialized in this program\") }\nfn native_buffer_static_name(_index: u8) -> &'static str { \"\" }\nfn native_buffer_write_dynamic(_bytes: &runtime::JsBytes<u8>, _args: Vec<NativeValue>) -> f64 { unreachable!(\"no Buffer write is reachable in this program\") }\nfn native_buffer_species() -> NativeValue { unreachable!(\"Buffer values are not materialized in this program\") }\nfn native_buffer_is_species(_value: &NativeValue) -> bool { false }\nfn native_fast_buffer_construct(_args: Vec<NativeValue>) -> NativeValue { unreachable!(\"Buffer values are not materialized in this program\") }\n");
        return;
    }
    out.push_str("fn native_buffer_write_dynamic(bytes: &runtime::JsBytes<u8>, args: Vec<NativeValue>) -> f64 { native_buffer_write(bytes, args) }\n");
    out.push_str(&values::byte_subclass_guards(
        module,
        include_str!("../buffer_values_support.rs"),
    ));
    out.push_str(include_str!("buffer_constructor_support.rs"));
    out.push_str("fn native_buffer_array_length(value: &NativeValue) -> Option<f64> { match value { NativeValue::Array(array) => Some(runtime::array_len(array)),\n");
    for (index, ty) in values::types(module).iter().enumerate() {
        match ty {
            Type::Array { elem } if **elem != Type::Dyn => {
                writeln!(
                    out,
                    "NativeValue::V{index}(array) => Some(runtime::array_len(array)),"
                )
                .unwrap();
            }
            Type::Record { shape_id }
                if module.records[*shape_id].tuple && values::specialized(ty, module) =>
            {
                writeln!(
                    out,
                    "NativeValue::V{index}(_) => Some({}.0),",
                    module.records[*shape_id].fields.len()
                )
                .unwrap();
            }
            _ => {}
        }
    }
    out.push_str("_ => None, } }\nfn native_buffer_copy(value: &NativeValue) -> Option<runtime::JsBytes<u8>> { match value {\n");
    for (index, ty) in values::types(module).iter().enumerate() {
        if matches!(ty, Type::Bytes { .. }) {
            let source = if *ty == Type::bytes() {
                "bytes".into()
            } else {
                "&runtime::bytes_from_array::<u8>(&runtime::bytes_to_array(bytes))".to_string()
            };
            writeln!(
                out,
                "NativeValue::V{index}(bytes) => Some(runtime::buffer_from_bytes({source})),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None, } }\nfn native_buffer_ordinary(value: &NativeValue) -> bool { match value { NativeValue::Object(_) | NativeValue::Record(..) => true,\n");
    for (index, ty) in values::types(module).iter().enumerate() {
        if let Type::Record { shape_id } = ty
            && !module.records[*shape_id].tuple
            && !record_storage::shared(&module.records[*shape_id], module)
        {
            writeln!(out, "NativeValue::V{index}(_) => true,").unwrap();
        }
    }
    out.push_str("_ => false, } }\n");
}
