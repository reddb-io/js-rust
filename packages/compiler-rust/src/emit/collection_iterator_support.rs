// Map iteration modes 0..=2 are shared with statically lowered values/keys/entries.
const MAP_ENTRIES: u8 = 2;
const SET_VALUES: u8 = 3;
const STRING_VALUES: u8 = 4;
const SET_ENTRIES: u8 = 5;

const COLLECTION_METHODS: &[&str] = &[
    "get", "set", "has", "delete", "clear", "keys", "values", "entries", "forEach",
    "add", "has", "delete", "clear", "forEach", "keys", "values", "entries",
];
fn native_collection_static(ctor: &NativeValue, key: &runtime::JsString) -> NativeValue {
    let map = matches!(ctor, NativeValue::MapConstructor);
    match key.well_formed_utf8() {
        Some("name") => NativeValue::String(runtime::string(if map { "Map" } else { "Set" })),
        Some("length") => NativeValue::Number(0.),
        Some("prototype") => native_builtin_prototype(if map { 59 } else { 68 }),
        _ => native_function_inherited(ctor, key).unwrap_or(NativeValue::Undefined),
    }
}
fn native_collection_method_call(op: u8, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let method = COLLECTION_METHODS[(op - 59) as usize];
    if op >= 68 {
        if op >= 73 {
            return native_collection_iterator(receiver, if op == 75 { SET_ENTRIES } else { SET_VALUES });
        }
        return native_set_invoke(&receiver, method, &args)
            .unwrap_or_else(|| runtime::throw_type_error("Incompatible Set receiver".into()));
    }
    if !matches!(receiver, NativeValue::Map(_)) && !native_value_is_typed_map(&receiver)
        && native_map_subclass_storage(&receiver, method).is_none() {
        runtime::throw_type_error("Incompatible Map receiver".into());
    }
    native_value_invoke(receiver.clone(), receiver, method, args, method)
}

fn native_collection_kind(value: &NativeValue) -> Option<u8> {
    match value {
        NativeValue::Map(_) => Some(MAP_ENTRIES),
        NativeValue::String(_) => Some(STRING_VALUES),
        _ if native_value_is_set(value) => Some(SET_VALUES),
        _ if native_value_is_typed_map(value) => Some(MAP_ENTRIES),
        _ => None,
    }
}

fn native_collection_iterator_tag(kind: u8) -> &'static str {
    match kind {
        STRING_VALUES => "String Iterator",
        SET_VALUES | SET_ENTRIES => "Set Iterator",
        _ => "Map Iterator",
    }
}

fn native_collection_iterator_prototype(kind: u8) -> NativeValue {
    let slot = match kind {
        STRING_VALUES => &NATIVE_STRING_ITERATOR_PROTOTYPE,
        SET_VALUES | SET_ENTRIES => &NATIVE_SET_ITERATOR_PROTOTYPE,
        _ => &NATIVE_MAP_ITERATOR_PROTOTYPE,
    };
    NativeValue::Object(slot.with(|slot| {
        slot.borrow_mut().get_or_insert_with(|| {
            let object = runtime::Gc::new(NativeMap {
                null_prototype: false,
                symbol_properties: None,
                entries: Vec::new(),
                hash_index: NativeHashIndex::default(),
            });
            native_set_instance_prototype(&object, native_iterator_prototype_value());
            object
        }).clone()
    }))
}

fn native_collection_iterator(receiver: NativeValue, kind: u8) -> NativeValue {
    let mut owner = receiver;
    let cursor = match kind {
        MAP_ENTRIES => native_map_cursor(&owner),
        SET_VALUES | SET_ENTRIES => native_set_storage(&owner).map(|set| NativeMapCursor::new(set.identity())),
        STRING_VALUES if !matches!(owner, NativeValue::Undefined | NativeValue::Null) => {
            let text = native_value_string(owner);
            let pieces = runtime::string_code_point_strings(&text);
            owner = NativeValue::Array(runtime::array_new(
                pieces.into_iter().map(NativeValue::String).collect()
            ));
            // This private array is immutable and needs no live deletion cursor.
            Some(NativeMapCursor { owner: 0, index: std::rc::Rc::new(std::cell::Cell::new(0)) })
        }
        _ => None,
    };
    if cursor.is_none() {
        runtime::throw_type_error("Symbol.iterator called on incompatible receiver".into());
    }
    NativeValue::MapValuesIterator(runtime::Gc::new(NativeMapValuesIterator {
        owner: Some(owner), cursor, kind,
    }))
}

fn native_map_values_next(iterator: runtime::Gc<NativeMapValuesIterator>) -> NativeValue {
    let value = iterator.with_mut(|iterator| {
        let owner = iterator.owner.as_ref()?;
        let cursor = iterator.cursor.as_ref().expect("live collection iterator");
        let index = cursor.index.get();
        let value = match iterator.kind {
            SET_VALUES | SET_ENTRIES => native_set_storage(owner).and_then(|set|
                set.with(|data| data.entries.get(index).map(|(value, _)| {
                    if iterator.kind == SET_ENTRIES {
                        NativeValue::Array(runtime::array_new(vec![value.clone(), value.clone()]))
                    } else { value.clone() }
                }))
            ),
            STRING_VALUES => match owner {
                NativeValue::Array(values) if (index as f64) < runtime::array_len(values) =>
                    Some(runtime::array_get(values, index as f64)),
                _ => None,
            },
            kind => native_map_entry_at(owner, index).map(|(key, value)| match kind {
                1 => key,
                MAP_ENTRIES => NativeValue::Array(runtime::array_new(vec![key, value])),
                _ => value,
            }),
        };
        if value.is_some() {
            cursor.index.set(index + 1);
        } else {
            iterator.owner = None;
            iterator.cursor = None;
        }
        value
    });
    match value {
        Some(value) => native_iterator_result(value, false),
        None => native_iterator_result(NativeValue::Undefined, true),
    }
}
