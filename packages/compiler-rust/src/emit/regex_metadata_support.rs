#[derive(Clone)]
struct NativeRegexGroups(NativeValue);
impl runtime::HeapValue for NativeRegexGroups {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        self.0.trace_native(tracer);
    }
}

fn native_regex_metadata<T: runtime::ArrayElement>(row: &runtime::JsArray<T>, key: &runtime::JsString) -> Option<NativeValue> {
    if key == "groups" {
        let (owner, groups) = runtime::array_regex_group_values(row)?;
        if groups.is_empty() {
            return Some(NativeValue::Undefined);
        }
        if let Some(cached) = runtime::weak_map_get::<NativeRegexGroups>(&owner, &owner) {
            return Some(cached.0);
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
        return Some(object);
    }
    if key == "indices" && runtime::array_regex_metadata(row).is_some() {
        runtime::throw_type_error("js-rust: native RegExp result indices are not supported yet".into());
    }
    if key == "index" {
        return Some(runtime::array_regex_metadata(row).map(|(index, _)| NativeValue::Number(index)).unwrap_or(NativeValue::Undefined));
    }
    if key == "input" {
        return Some(runtime::array_regex_metadata(row).map(|(_, input)| NativeValue::String(input)).unwrap_or(NativeValue::Undefined));
    }
    None
}
