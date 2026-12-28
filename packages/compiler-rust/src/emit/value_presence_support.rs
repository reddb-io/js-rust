// Ordinary data records have the unmodified intrinsic Object.prototype.
// Prototype setters and symbol slots remain fenced at their write sites.
// rawJSON is handled separately: its object has a null prototype.
fn native_object_prototype_has_key(key: &runtime::JsString) -> bool {
    matches!(key.well_formed_utf8(), Some(
        "constructor" | "__defineGetter__" | "__defineSetter__" | "hasOwnProperty"
        | "__lookupGetter__" | "__lookupSetter__" | "isPrototypeOf"
        | "propertyIsEnumerable" | "toString" | "valueOf" | "__proto__" | "toLocaleString"
    ))
}

/// The keys of `for (key in value)`: the enumerable own keys, then those of
/// each prototype that nothing nearer to the value shadows.
fn native_for_in_keys(value: NativeValue) -> NativeValue {
    let keys = native_value_keys(value.clone());
    let mut next = match &value {
        NativeValue::Object(object) | NativeValue::Record(_, object) => {
            native_instance_prototype(object)
        }
        _ => native_instance_enumerable_prototype(&value),
    };
    let NativeValue::Array(listed) = &keys else {
        return keys;
    };
    let mut seen = Vec::new();
    while let Some(prototype) = next {
        let inherited = match &prototype {
            NativeValue::Object(object) | NativeValue::Record(_, object) => native_instance_prototype(object),
            prototype if native_value_is_instance(prototype) => native_instance_enumerable_prototype(prototype),
            _ => break,
        };
        if seen.is_empty() {
            seen = native_value_own_keys(&value);
        }
        next = inherited;
        if let NativeValue::Array(inherited) = native_value_keys(prototype.clone()) {
            for index in 0..runtime::array_len(&inherited) as usize {
                let key = runtime::array_get(&inherited, index as f64);
                if matches!(&key, NativeValue::String(name) if !seen.contains(name)) {
                    runtime::array_push(listed, key);
                }
            }
        }
        seen.extend(native_value_own_keys(&prototype));
    }
    keys
}

fn native_bytes_prototype_has_key(key: &runtime::JsString, buffer: bool) -> bool {
    let typed_array = matches!(key.well_formed_utf8(), Some(
        "at" | "buffer" | "byteLength" | "byteOffset" | "BYTES_PER_ELEMENT"
        | "copyWithin" | "entries" | "every" | "fill" | "filter" | "find" | "findIndex"
        | "findLast" | "findLastIndex" | "forEach" | "includes" | "indexOf"
        | "join" | "keys" | "lastIndexOf" | "length" | "map" | "reduce"
        | "reduceRight" | "reverse" | "set" | "slice" | "some" | "sort"
        | "subarray" | "toLocaleString" | "toReversed" | "toSorted"
        | "toString" | "values" | "with"
    ));
    let buffer_method = buffer && matches!(key.well_formed_utf8(), Some(
        "asciiSlice" | "asciiWrite" | "base64Slice" | "base64Write"
        | "compare" | "copy" | "equals" | "hexSlice" | "hexWrite"
        | "readBigInt64BE" | "readBigInt64LE" | "readBigUInt64BE"
        | "readBigUInt64LE" | "readDoubleBE" | "readDoubleLE" | "readFloatBE"
        | "readFloatLE" | "readInt8" | "readInt16BE" | "readInt16LE"
        | "readInt32BE" | "readInt32LE" | "readIntBE" | "readIntLE"
        | "readUInt8" | "readUInt16BE" | "readUInt16LE" | "readUInt32BE"
        | "readUInt32LE" | "readUIntBE" | "readUIntLE" | "swap16" | "swap32"
        | "swap64" | "toJSON" | "ucs2Slice" | "ucs2Write" | "utf8Slice"
        | "utf8Write" | "write" | "writeBigInt64BE" | "writeBigInt64LE"
        | "writeBigUInt64BE" | "writeBigUInt64LE" | "writeDoubleBE"
        | "writeDoubleLE" | "writeFloatBE" | "writeFloatLE" | "writeInt8"
        | "writeInt16BE" | "writeInt16LE" | "writeInt32BE" | "writeInt32LE"
        | "writeIntBE" | "writeIntLE" | "writeUInt8" | "writeUInt16BE"
        | "writeUInt16LE" | "writeUInt32BE" | "writeUInt32LE" | "writeUIntBE"
        | "writeUIntLE"
    ));
    typed_array || buffer_method || native_object_prototype_has_key(key)
}
