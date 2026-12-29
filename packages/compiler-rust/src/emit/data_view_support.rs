// A DataView crossing an untyped function boundary keeps the same backing
// bytes as a typed view. Methods must use the call receiver, even if extracted.
const NATIVE_DATA_VIEW_METHODS: [(&str, &str, &str); 10] = [
    ("getInt8", "setInt8", "i8"),
    ("getUint8", "setUint8", "u8"),
    ("getInt16", "setInt16", "i16"),
    ("getUint16", "setUint16", "u16"),
    ("getInt32", "setInt32", "i32"),
    ("getUint32", "setUint32", "u32"),
    ("getFloat32", "setFloat32", "f32"),
    ("getFloat64", "setFloat64", "f64"),
    ("getBigInt64", "setBigInt64", "i64"),
    ("getBigUint64", "setBigUint64", "u64"),
];

const NATIVE_DATA_VIEW_STORAGE: &str = "\0js-rust.dataview.storage";

fn native_data_view_storage(receiver: &NativeValue) -> NativeValue {
    if let NativeValue::Record(_, object) = receiver
        && native_value_is_data_view(receiver)
    {
        return native_record_property(object, NATIVE_DATA_VIEW_STORAGE);
    }
    runtime::throw_type_error("Method DataView.prototype called on incompatible receiver".into())
}

fn native_data_view_property(receiver: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    let key = key.well_formed_utf8()?;
    match key {
        NATIVE_DATA_VIEW_STORAGE => Some(NativeValue::Undefined),
        "buffer" | "byteLength" | "byteOffset" => {
            let storage = native_data_view_storage(receiver);
            let property = match key {
                "buffer" => "buffer",
                "byteLength" => "length",
                _ => "byteOffset",
            };
            Some(native_value_get_static(storage, property))
        }
        _ => NATIVE_DATA_VIEW_METHODS.iter().find_map(|&(get, set, _)| {
            let name = if key == get { get } else if key == set { set } else { return None };
            Some(NativeValue::Host("DataView.prototype", name))
        }),
    }
}

fn native_data_view_call(name: &str, receiver: &NativeValue, args: &[NativeValue]) -> NativeValue {
    let bytes = native_value_bytes(&native_data_view_storage(receiver)).expect("DataView storage");
    let &(_, set, kind) = NATIVE_DATA_VIEW_METHODS.iter()
        .find(|&&(get, set, _)| get == name || set == name)
        .expect("DataView method");
    let argument = |i: usize| args.get(i).cloned().unwrap_or(NativeValue::Undefined);
    let offset = native_compare_number(&native_compare_primitive(argument(0)));
    let little = native_value_test(&argument(if name == set { 2 } else { 1 }), "truthy");
    let big = matches!(kind, "i64" | "u64");
    if name != set {
        return if big {
            NativeValue::BigInt(runtime::data_view_get_big(&bytes, kind == "i64", offset, little))
        } else {
            NativeValue::Number(runtime::data_view_get(&bytes, kind, offset, little))
        };
    }
    let value = native_compare_primitive(argument(1));
    if big {
        let value = match value {
            NativeValue::BigInt(value) => value,
            NativeValue::Boolean(value) => runtime::bigint_from_bool(value),
            NativeValue::String(value) => runtime::bigint_from_string(&value),
            _ => runtime::throw_type_error(format!("Cannot convert {} to a BigInt", native_value_inspect(value))),
        };
        runtime::data_view_set_big(&bytes, offset, &value, little);
    } else {
        runtime::data_view_set(&bytes, kind, offset, native_compare_number(&value), little);
    }
    NativeValue::Undefined
}
