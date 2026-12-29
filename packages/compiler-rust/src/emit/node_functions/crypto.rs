fn native_node_crypto_call(name: &str, _: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let algorithm = |name: &str| match argument(0) {
        NativeValue::String(algorithm) => algorithm,
        value => native_fs_invalid(name, "of type string", &value),
    };
    match name {
        "createHash" => native_box_crypto_hash(runtime::crypto_hash_new(&algorithm("algorithm"))),
        "createHmac" => {
            let algorithm = algorithm("hmac");
            let key = match argument(1) {
                NativeValue::String(key) => {
                    runtime::buffer_from_string(&key, &runtime::string("utf8"))
                }
                key => native_file_handle_bytes(key.clone()).unwrap_or_else(|| {
                    native_fs_invalid(
                        "key",
                        "of type string or an instance of ArrayBuffer, Buffer, TypedArray, DataView, KeyObject, or CryptoKey",
                        &key,
                    )
                }),
            };
            native_box_crypto_hash(runtime::crypto_hash_new_hmac(&algorithm, &key))
        }
        "getRandomValues" => native_crypto_get_random_values(argument(0)),
        _ => native_host_unported("crypto", name),
    }
}
