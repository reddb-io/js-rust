// Adapter over the compiler's owning data representation. Traversal, callback
// ordering, indentation and cycle tracking live in the shared Rust runtime.
impl runtime::NativeJsonValue for NativeValue {
    fn json_kind(&self) -> runtime::NativeJsonKind { native_json_kind(self) }
    fn json_raw_json(&self) -> Option<runtime::JsRawJson> { if let Self::RawJson(value) = self { Some(value.clone()) } else { None } }
    fn json_from_raw_json(value: runtime::JsRawJson) -> Self { Self::RawJson(value) }
    fn json_undefined() -> Self { Self::Undefined }
    fn json_from_node(node: runtime::JsonNode) -> Self {
        match node {
            runtime::JsonNode::Null => Self::Null,
            runtime::JsonNode::Bool(v) => Self::Boolean(v),
            runtime::JsonNode::Number(v) => Self::Number(v),
            runtime::JsonNode::String(v) => Self::String(v),
            runtime::JsonNode::Array(values) => Self::Array(runtime::array_new(values.into_iter().map(Self::json_from_node).collect())),
            runtime::JsonNode::Object(values) => {
                let mut data = NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::with_capacity(values.len()), hash_index: NativeHashIndex::default() };
                for (key, value) in values { native_property_store(&mut data, key, Self::json_from_node(value)); }
                Self::Object(runtime::Gc::new(data))
            }
        }
    }
    fn json_root(value: Self) -> Self { Self::Object(runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: vec![(runtime::JsString::default(), value)], hash_index: NativeHashIndex::default() })) }
    fn json_get(&self, key: &runtime::JsString) -> Self { native_value_get(self.clone(), key.clone()) }
    fn json_define(&self, key: &runtime::JsString, value: Self) {
        if native_getter_has_any(self) { runtime::throw_error_code("js-rust JSR1031: JSON reviver writes with accessors are not ported".into(), "JSR1031"); }
        match self {
            Self::Object(object) | Self::Record(_, object) => object.with_mut(|data| js_data_set(&mut data.entries, key.clone(), value)),
            Self::Array(array) => runtime::array_set(array, key.parse::<f64>().expect("JSON array index"), value),
            _ => runtime::throw_type_error("js-rust: JSON reviver property creation requires a native data object".into()),
        }
    }
    fn json_delete(&self, key: &runtime::JsString) {
        if native_getter_has_any(self) { runtime::throw_error_code("js-rust JSR1031: JSON reviver deletion with accessors is not ported".into(), "JSR1031"); }
        match self {
            Self::Object(object) | Self::Record(_, object) => object.with_mut(|data| native_remove_property(data, key)),
            Self::Array(array) => { runtime::array_delete(array, key.parse::<f64>().expect("JSON array index")); },
            _ => runtime::throw_type_error("js-rust: JSON reviver property deletion requires a native data object".into()),
        }
    }
    fn json_keys(&self) -> Vec<runtime::JsString> {
        let mut keys = native_value_own_keys(self);
        keys.retain(|key| native_getter_enumerable(self, key));
        keys.sort_by_key(|key| key.parse::<u32>().ok().filter(|i| *i != u32::MAX && *key == i.to_string()).map(|i| (0,i)).unwrap_or((1,0)));
        keys.into_iter().map(runtime::JsString::from).collect()
    }
    fn json_call(&self, holder: &Self, args: &[Self]) -> Self { native_value_call_with_this(self.clone(), holder.clone(), args.to_vec(), "JSON callback") }
    fn json_primitive_string(&self) -> runtime::JsString { runtime::string(&native_value_string(self.clone())) }
    fn json_native(&self) -> Option<Self> {
        match self {
            Self::Date(date) => {
                let time = runtime::date_value_time(date);
                Some(if time.is_nan() { Self::Null } else { Self::String(runtime::date_to_iso(time)) })
            }
            Self::Url(url) => Some(Self::String(runtime::url_href(url))),
            _ if native_value_is_buffer(self) => {
                let bytes = native_value_bytes(self)?;
                let data = (0..runtime::bytes_len(&bytes) as usize).map(|index| Self::Number(runtime::bytes_get(&bytes, index as f64))).collect();
                Some(native_literal_object(vec![
                    (runtime::string("type"), Self::String(runtime::string("Buffer"))),
                    (runtime::string("data"), Self::Array(runtime::array_new(data))),
                ]))
            }
            _ => None,
        }
    }
    fn json_unboxed(self) -> Self { match native_boxed_payload(&self) { Some((_, payload)) => payload, None => self } }
    fn json_constructor(&self) -> Option<runtime::JsString> { native_inspect_instance_constructor(self).map(|name| runtime::string(&name)) }
}
