#[derive(Clone)]
struct NativeRegexGroups(NativeValue);
impl runtime::HeapValue for NativeRegexGroups {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        self.0.trace_native(tracer);
    }
}

// Every array type instantiates this function, so it only reads the row.
fn native_regex_metadata<T: runtime::ArrayElement>(row: &runtime::JsArray<T>, key: &runtime::JsString) -> Option<NativeValue> {
    if key == "groups" {
        let (owner, groups) = runtime::array_regex_group_values(row)?;
        return Some(native_regex_groups(owner, groups));
    }
    if key == "indices" || key == "index" || key == "input" {
        return native_regex_match_field(runtime::array_regex_metadata(row), key);
    }
    None
}
fn native_regex_groups(owner: runtime::WeakKey, groups: Vec<(runtime::JsString, Option<runtime::JsString>)>) -> NativeValue {
    if groups.is_empty() {
        return NativeValue::Undefined;
    }
    if let Some(cached) = runtime::weak_map_get::<NativeRegexGroups>(&owner, &owner) {
        return cached.0;
    }
    let object = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: true,
        symbol_properties: None,
        entries: groups.into_iter().map(|(name, value)| {
            (name, value.map(NativeValue::String).unwrap_or(NativeValue::Undefined))
        }).collect(),
        hash_index: NativeHashIndex::default(),
    }));
    runtime::weak_map_set(&owner, &owner, NativeRegexGroups(object.clone()));
    object
}
fn native_regex_match_field(found: Option<(f64, runtime::JsString)>, key: &runtime::JsString) -> Option<NativeValue> {
    if key == "indices" {
        if found.is_some() {
            runtime::throw_type_error("js-rust: native RegExp result indices are not supported yet".into());
        }
        return None;
    }
    Some(match found {
        Some((index, _)) if key == "index" => NativeValue::Number(index),
        Some((_, input)) => NativeValue::String(input),
        None => NativeValue::Undefined,
    })
}
