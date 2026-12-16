// Raw HMAC keys use an off-object, weakly associated slot. Public metadata
// is never used to authorize operations or to select the digest.
#[derive(Clone)]
struct NativeHmacKey {
    material: runtime::JsBytes<u8>,
    digest: &'static str,
    sign: bool,
    verify: bool,
}
impl runtime::HeapValue for NativeHmacKey {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        tracer.edge(&self.material);
    }
}

fn native_hmac_bytes(value: &NativeValue) -> Option<runtime::JsBytes<u8>> {
    match value {
        NativeValue::ArrayBuffer(bytes) => Some(bytes.clone()),
        _ => native_value_bytes(value),
    }
}

fn native_hmac_algorithm(value: &NativeValue) -> String {
    let name = match value {
        NativeValue::String(_) => value.clone(),
        _ => native_value_get(value.clone(), "name".into()),
    };
    native_value_string(name)
        .to_utf8_lossy()
        .to_ascii_uppercase()
}

fn native_hmac_import(args: &[NativeValue]) -> Result<NativeValue, &'static str> {
    if !matches!(&args[0], NativeValue::String(s) if s == "raw")
        || native_hmac_algorithm(&args[2]) != "HMAC"
    {
        return Err("NotSupportedError");
    }
    let Some(bytes) = native_hmac_bytes(&args[1]) else {
        return Err("TypeError");
    };
    let bits = runtime::bytes_len(&bytes) * 8.0;
    if bits == 0.0 {
        return Err("DataError");
    }
    let hash = native_hmac_algorithm(&native_value_get(args[2].clone(), "hash".into()));
    let digest = match hash.as_str() {
        "SHA-256" => "sha256",
        "SHA-384" => "sha384",
        "SHA-512" => "sha512",
        _ => return Err("NotSupportedError"),
    };
    match native_value_get(args[2].clone(), "length".into()) {
        NativeValue::Undefined => {}
        NativeValue::Number(n) if n == bits => {}
        _ => return Err("DataError"),
    }
    let Some(usages) = native_array_to_dynamic(&args[4]) else {
        return Err("TypeError");
    };
    let usages = runtime::array_values(&usages);
    if usages.is_empty() {
        return Err("SyntaxError");
    }
    let mut sign = false;
    let mut verify = false;
    for item in &usages {
        match item {
            NativeValue::String(name) if name == "sign" => sign = true,
            NativeValue::String(name) if name == "verify" => verify = true,
            _ => return Err("SyntaxError"),
        }
    }
    let algorithm = native_ordinary_object_construct(Vec::new());
    let hash_value = native_ordinary_object_construct(Vec::new());
    native_value_set(
        hash_value.clone(),
        "name".into(),
        NativeValue::String(runtime::string(&hash)),
    );
    native_value_set(
        algorithm.clone(),
        "name".into(),
        NativeValue::String("HMAC".into()),
    );
    native_value_set(algorithm.clone(), "hash".into(), hash_value);
    native_value_set(
        algorithm.clone(),
        "length".into(),
        NativeValue::Number(bits),
    );
    let key = native_ordinary_object_construct(Vec::new());
    for (name, value) in [
        ("type", NativeValue::String("secret".into())),
        ("algorithm", algorithm),
        (
            "extractable",
            NativeValue::Boolean(matches!(args[3], NativeValue::Boolean(true))),
        ),
        ("usages", NativeValue::Array(runtime::array_new(usages))),
    ] {
        native_define_ordinary_data_descriptor(
            &key,
            &runtime::string(name),
            runtime::DataDescriptor {
                value: Some(value),
                writable: Some(false),
                enumerable: Some(false),
                configurable: Some(false),
            },
        );
    }
    let NativeValue::Object(storage) = &key else {
        unreachable!()
    };
    let id = runtime::WeakKey::new(storage);
    runtime::weak_map_set(
        &id,
        &id,
        NativeHmacKey {
            material: runtime::bytes_copy(&bytes),
            digest,
            sign,
            verify,
        },
    );
    Ok(key)
}

fn native_hmac_operation(op: &str, args: &[NativeValue]) -> Result<NativeValue, &'static str> {
    if op == "importKey" {
        return native_hmac_import(args);
    }
    if native_hmac_algorithm(&args[0]) != "HMAC" {
        return Err("NotSupportedError");
    }
    let NativeValue::Object(storage) = &args[1] else {
        return Err("TypeError");
    };
    let id = runtime::WeakKey::new(storage);
    let key = runtime::weak_map_get::<NativeHmacKey>(&id, &id).ok_or("TypeError")?;
    let verify = op == "verify";
    if !(if verify { key.verify } else { key.sign }) {
        return Err("InvalidAccessError");
    }
    let data = native_hmac_bytes(&args[if verify { 3 } else { 2 }]).ok_or("TypeError")?;
    let tag = runtime::crypto_hmac_buffer(&runtime::string(key.digest), &key.material, &data);
    if verify {
        let signature = native_hmac_bytes(&args[2]).ok_or("TypeError")?;
        Ok(NativeValue::Boolean(
            runtime::bytes_len(&signature) == runtime::bytes_len(&tag)
                && runtime::crypto_timing_safe_equal(&signature, &tag),
        ))
    } else {
        Ok(NativeValue::ArrayBuffer(runtime::bytes_copy(&tag)))
    }
}

fn native_hmac_promise(op: &str, args: Vec<NativeValue>) -> runtime::JsPromise<NativeValue> {
    match native_hmac_operation(op, &args) {
        Ok(value) => runtime::promise_resolved(value),
        Err(name) => runtime::promise_rejected(runtime::caught_value(runtime::error_new_code(
            name,
            runtime::string("Unsupported or invalid Web Crypto operation"),
            "JSR1031",
        ))),
    }
}
