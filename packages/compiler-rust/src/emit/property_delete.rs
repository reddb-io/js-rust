//! Owning storage implements the shared Rust deletion protocol.
use super::*;
use std::fmt::Write;

pub(super) fn definitions(module: &Emission<'_>, out: &mut String) {
    out.push_str(r#"
impl runtime::NativeDeleteValue for NativeValue {
    fn delete_own_property(&self, key: &runtime::JsString) -> runtime::NativeDeleteResult {
        use runtime::NativeDeleteResult as D;
        if *key == "undefined" && let Some(owner) = native_bytes_property_key(self) {
            runtime::weak_map_delete::<NativeValue>(&owner, &owner);
            return D::Deleted;
        }
        if let Some(properties) = native_function_properties(self) {
            native_function_data_key(key);
            if !native_getter_delete(self, key) { return D::Unsupported("non-configurable getter on a function"); }
            properties.with_mut(|data| native_remove_property(data, key));
            return D::Deleted;
        }
        if native_value_is_array(self) && native_getter_lookup(self, key).is_some() && !native_getter_delete(self, key) {
            return D::NonConfigurable("[object Array]");
        }
        match self {
            Self::Undefined | Self::Null => D::Nullish,
"#);
    if !module.classes.is_empty() {
        out.push_str(
            r#"            Self::Instance(_) => match native_instance_property_delete(self, key) {
                Some(true) => D::Deleted,
                Some(false) => D::NonConfigurable("\x23<Object>"),
                None => unreachable!("instance deletion receiver"),
            },
"#,
        );
    }
    out.push_str(r#"
            Self::Regex(regex) => {
                if *key == "lastIndex" { return D::NonConfigurable("[object RegExp]"); }
                native_regex_properties(regex).delete_own_property(key)
            }
            Self::Promise(promise) => {
                runtime::promise_own_delete(promise, &native_promise_data_key(key));
                D::Deleted
            }
            Self::Object(object) | Self::Record(_, object) => {
                if !native_getter_delete(self, key) { return D::NonConfigurable("\x23<Object>"); }
                object.with_mut(|data| native_remove_property(data, key));
                D::Deleted
            }
            Self::Array(array) => runtime::native_array_delete(array, key),
            Self::String(text) => runtime::native_string_delete(text, key),
            Self::Number(_) | Self::Boolean(_) | Self::BigInt(_) | Self::Symbol(_) => D::Deleted,
            Self::RawJson(_) => if *key == "rawJSON" { D::NonConfigurable("[object Object]") } else { D::Deleted },
"#);
    for (index, ty) in values::types(module).iter().enumerate() {
        // Typed reads must be able to observe a hole as undefined. Other
        // element layouts remain refused until their reads have that ABI.
        if matches!(ty, Type::Array { elem } if matches!(&**elem, Type::Union { union_id } if {
            let arms = &module.unions[*union_id].arms;
            arms.contains(&Type::Undefined)
                && (arms.iter().all(|arm| !matches!(arm, Type::Record { .. }))
                    || (arms.iter().filter(|arm| matches!(arm, Type::Record { .. })).count() == 1
                        && arms.iter().all(|arm| matches!(arm, Type::Record { .. } | Type::Undefined | Type::Null))))
                && arms.iter().all(|arm| match arm {
                    Type::F64 | Type::Bool | Type::String | Type::Undefined | Type::Null => true,
                    Type::Record { shape_id } => {
                        record_storage::shared(&module.records[*shape_id], module)
                    }
                    _ => false,
                })
        })) {
            writeln!(
                out,
                "Self::V{index}(array) => runtime::native_array_delete(array, key),"
            )
            .unwrap();
        }
        if let Type::Record { shape_id } = ty
            && module.records[*shape_id].index_value.is_some()
            && !record_storage::shared(&module.records[*shape_id], module)
        {
            writeln!(out, "Self::V{index}(object) => {{ object.with_mut(|data| data.overflow.retain(|(name, _)| name != key)); D::Deleted }},").unwrap();
        }
    }
    out.push_str("_ => D::Unsupported(\"this specialized value\"),\n} } }\n");
}
