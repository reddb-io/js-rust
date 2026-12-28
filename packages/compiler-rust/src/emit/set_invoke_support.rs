// Methods called on a typed Set reached through an erased value (zod's
// `bag.patterns ?? (bag.patterns = new Set())`). `add` checks the element
// against the Set's native view; lookups compare boxed values directly.
fn native_typed_set_invoke<T: 'static>(
    set: &NativeTypedSet<T>,
    receiver: &NativeValue,
    method: &str,
    args: &[NativeValue],
) -> Option<NativeValue> {
    let value = args.first().cloned().unwrap_or(NativeValue::Undefined);
    Some(match method {
        "add" => {
            let _ = (set.read)(&value);
            let value = native_map_key(value);
            let hash = native_value_key_hash(&value);
            js_map_set(&set.storage, value, true, hash, native_value_same_key);
            receiver.clone()
        }
        "has" => {
            let value = native_map_key(value);
            let hash = native_value_key_hash(&value);
            NativeValue::Boolean(js_map_has(&set.storage, &value, hash, native_value_same_key))
        }
        "delete" => {
            let value = native_map_key(value);
            let hash = native_value_key_hash(&value);
            NativeValue::Boolean(js_map_delete(&set.storage, &value, hash, native_value_same_key))
        }
        "clear" => {
            js_map_clear(&set.storage);
            NativeValue::Undefined
        }
        // Set.prototype.forEach visits live entries in insertion order:
        // values added during iteration are visited, deleted ones skipped.
        "forEach" => {
            let callback = value;
            if !native_value_is_function(&callback) {
                runtime::throw_type_error(format!("{} is not a function", native_value_inspect(callback)));
            }
            let this_arg = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            let cursor = NativeMapCursor::new(set.identity());
            loop {
                let index = cursor.index.get();
                let Some(entry) = set.storage.with(|data| data.entries.get(index).map(|(entry, _)| entry.clone())) else {
                    break;
                };
                cursor.index.set(index + 1);
                native_value_call_with_this(callback.clone(), this_arg.clone(), vec![entry.clone(), entry, receiver.clone()], "Set.prototype.forEach");
            }
            NativeValue::Undefined
        }
        "values" | "keys" => native_collection_iterator(receiver.clone(), SET_VALUES),
        "entries" => native_collection_iterator(receiver.clone(), SET_ENTRIES),
        _ => return None,
    })
}

fn native_set_method_name(method: &str) -> bool {
    matches!(method, "add" | "has" | "delete" | "clear" | "forEach" | "values" | "keys" | "entries")
}
