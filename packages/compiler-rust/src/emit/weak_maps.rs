//! WeakMap library operations snapshot arguments before validating the key.
use super::*;
pub(super) fn expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    let Expr::LibCall { r#fn, args, .. } = value else {
        return None;
    };
    let operation = r#fn.strip_prefix("weakmap.")?;
    let emit = |value: &Expr| expr(value, function, module);
    let key = if matches!(args[1].ty(), Type::Object { .. }) {
        "Some(runtime::WeakKey::new(&key))"
    } else {
        "native_value_weak_key(&key)"
    };
    let result = match operation {
        "get" => {
            "key.as_ref().and_then(|key| runtime::weak_map_get::<NativeValue>(&owner, key)).unwrap_or(NativeValue::Undefined)"
        }
        "has" => {
            "key.as_ref().is_some_and(|key| runtime::weak_map_has::<NativeValue>(&owner, key))"
        }
        "delete" => {
            "key.as_ref().is_some_and(|key| runtime::weak_map_delete::<NativeValue>(&owner, key))"
        }
        "set" => {
            r#"match key { Some(key) => runtime::weak_map_set(&owner, &key, value), None => runtime::throw_type_error("Invalid value used as weak map key".into()) }"#
        }
        _ => return None,
    };
    Some(format!(
        "{{ let receiver = {}; let key = {}; {} let owner = runtime::WeakKey::new(&receiver); let key = {key}; {result} }}",
        emit(&args[0]),
        emit(&args[1]),
        if operation == "set" {
            format!("let value = {};", emit(&args[2]))
        } else {
            String::new()
        }
    ))
}
