//! One traced instance identity across ordinary and Error class hierarchies.
use super::*;
use std::fmt::Write;

pub(super) fn lazy_constructor_capture(
    function: &Function,
    id: &str,
    module: &Emission<'_>,
) -> bool {
    let Some(name) = function
        .name
        .strip_prefix('%')
        .and_then(|name| name.strip_suffix(".constructor"))
    else {
        return false;
    };
    let Some(class) = module.class(name) else {
        return false;
    };
    if class.captures.is_empty() || function.params.len() < class.captures.len() {
        return false;
    }
    let captures = &function.params[function.params.len() - class.captures.len()..];
    if captures.iter().any(|param| {
        function
            .locals
            .iter()
            .any(|local| local.id == param.local_id && local.boxed)
    }) {
        return false;
    }
    captures.iter().any(|param| param.local_id == id)
}

/// Binds `class` to the class value that holds a capture: the receiver's
/// class, or its ancestor with the declaring layout.
fn capture_owner(
    receiver: &Expr,
    owner: usize,
    function: &Function,
    module: &Emission<'_>,
) -> String {
    let value = expr(receiver, function, module);
    let class = if matches!(receiver.ty(), Type::Classval { .. }) {
        value
    } else {
        format!("{value}.with(|object| object.class)")
    };
    format!(
        "let mut class = {class}; while native_class_layout(class) != {owner} {{ class = native_class_parent(class).expect(\"validated class capture ancestor\"); }}"
    )
}

/// The binding a nested class shares with the class whose member creates it.
fn shared_class_capture(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    let capture = match value {
        Expr::VarRef { local_id, .. } if lazy_constructor_capture(function, local_id, module) => {
            return Some(format!("{local_id}.clone()"));
        }
        Expr::VarRef { local_id, .. } => lazy_class_capture(function, local_id)?,
        value => value,
    };
    let Expr::LibCall { r#fn, args, .. } = capture else {
        return None;
    };
    if r#fn != "class.capture" {
        return None;
    }
    let (Expr::NumLit { value: index, .. }, Expr::StrLit { value: owner, .. }) =
        (&args[1], &args[2])
    else {
        unreachable!("validated class capture descriptor")
    };
    let owner = module
        .classes
        .iter()
        .position(|class| class.name == *owner)
        .expect("validated class capture owner");
    Some(format!(
        "{{ {} native_class_capture_bindings(class).swap_remove({}) }}",
        capture_owner(&args[0], owner, function, module),
        *index as usize
    ))
}

fn undefined(module: &Emission<'_>, ty: &Type) -> String {
    if *ty == Type::Dyn {
        return "NativeValue::Undefined".into();
    }
    let Type::Union { union_id } = ty else {
        unreachable!("validated optional class slot")
    };
    let tag = module.unions[*union_id]
        .arms
        .iter()
        .position(|a| *a == Type::Undefined)
        .unwrap();
    format!("U{union_id}::V{tag}(())")
}

fn has_registry_brand(module: &Emission<'_>, class_name: &str) -> bool {
    let mut class = module.class(class_name);
    while let Some(current) = class {
        if current.symbol_brand.is_some() {
            return true;
        }
        class = current.base.as_deref().and_then(|base| module.class(base));
    }
    false
}

/// The runtime error constructors the global object exposes by name.
pub(super) fn global_error_class(class: &crate::ir::Class) -> bool {
    class.runtime
        && matches!(
            class.js_name.as_str(),
            "Error"
                | "TypeError"
                | "RangeError"
                | "SyntaxError"
                | "ReferenceError"
                | "EvalError"
                | "URIError"
                | "AggregateError"
        )
}

/// Records a written field as an own property. The internal slots of a builtin
/// class have names like `[[WeakSetData]]` and no property.
fn own_key(name: &str) -> String {
    if name.starts_with("[[") {
        return String::new();
    }
    format!(
        "let key = runtime::JsString::from({name:?}); if !object.own_keys.contains(&key) {{ object.own_keys.push(key); }}"
    )
}

fn global_class_definitions(module: &Emission<'_>, output: &mut String) {
    output.push_str("fn native_install_class_globals(_global: &NativeValue) {\n");
    let types = values::types(module);
    for (index, class) in module.classes.iter().enumerate() {
        if !global_error_class(class) {
            continue;
        }
        let ty = Type::Classval {
            class_name: class.name.clone(),
        };
        if let Some(value) = types.iter().position(|candidate| *candidate == ty) {
            writeln!(
                output,
                "native_install_global(_global, {:?}, NativeValue::V{value}(NativeClass({index})), false);",
                class.js_name
            )
            .unwrap();
        }
    }
    output.push_str("}\n");
}

/// The static members each class declares, and the function value of each one
/// that lowering demanded. The rest refuse by name instead of reading as
/// undefined.
fn class_statics(module: &Emission<'_>, output: &mut String) {
    let functions = module
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut names = String::new();
    let mut values = String::new();
    let mut writes = String::new();
    for (index, class) in module.classes.iter().enumerate() {
        if class.static_names.is_empty() {
            continue;
        }
        let declared = class
            .static_names
            .iter()
            .map(|member| member.name.as_str())
            .collect::<Vec<_>>();
        writeln!(names, "{index} => &{declared:?},").unwrap();
        for member in &class.static_names {
            let name = &member.name;
            let setter = format!("%{}.static.{name}$setter", class.name);
            if functions.contains(setter.as_str()) {
                let value = function_name(&setter);
                writeln!(
                    writes,
                    "({index}, {name:?}) => NativeClassStaticWrite::Setter({value}(class)),"
                )
                .unwrap();
            } else if member.getter && !member.setter {
                writeln!(
                    writes,
                    "({index}, {name:?}) => NativeClassStaticWrite::ReadOnly,"
                )
                .unwrap();
            } else if !member.setter {
                writeln!(
                    writes,
                    "({index}, {name:?}) => NativeClassStaticWrite::Data,"
                )
                .unwrap();
            }
            if member.setter && !member.getter {
                writeln!(
                    values,
                    "({index}, {name:?}) => NativeClassStatic::WriteOnly,"
                )
                .unwrap();
            }
            for (suffix, kind) in [("value", "Method"), ("getter", "Getter")] {
                let function = format!("%{}.static.{name}${suffix}", class.name);
                if functions.contains(function.as_str()) {
                    let value = function_name(&function);
                    writeln!(
                        values,
                        "({index}, {name:?}) => NativeClassStatic::{kind}({value}(class)),"
                    )
                    .unwrap();
                }
            }
        }
    }
    writeln!(output, "fn native_class_static_names(layout: usize) -> &'static [&'static str] {{ match layout {{\n{names}_ => &[] }} }}").unwrap();
    writeln!(output, "fn native_class_static_value(class: NativeClass, key: &runtime::JsString) -> NativeClassStatic {{ match (native_class_layout(class), key.well_formed_utf8().unwrap_or_default()) {{\n{values}_ => runtime::throw_error_code(format!(\"js-rust: static member '{{key}}' of class '{{}}' is not ported through an untyped value\", native_class_js_name(class)), \"JSR1031\"),\n}} }}").unwrap();
    writeln!(output, "fn native_class_static_write(class: NativeClass, key: &runtime::JsString) -> NativeClassStaticWrite {{ match (native_class_layout(class), key.well_formed_utf8().unwrap_or_default()) {{\n{writes}_ => runtime::throw_error_code(format!(\"js-rust: static setter '{{key}}' of class '{{}}' is not ported through an untyped value\", native_class_js_name(class)), \"JSR1031\"),\n}} }}").unwrap();
    output.push_str(include_str!("class_statics_support.rs"));
}

/// The stream class that a layout of the program is.
pub(super) fn stream_class(class: &str) -> Option<&'static str> {
    let name = class.strip_prefix("native_builtin_")?;
    crate::builtins::STREAM_CLASSES
        .into_iter()
        .find(|own| *own == name)
}
pub(super) fn has_streams(module: &Emission<'_>) -> bool {
    module
        .classes
        .iter()
        .any(|class| class.name == "native_builtin_Readable")
}
/// What the stream support needs to know about the class layouts.
fn stream_classes(module: &Emission<'_>, output: &mut String) {
    let layouts = module
        .classes
        .iter()
        .enumerate()
        .filter_map(|(index, layout)| Some((index, stream_class(&layout.name)?)))
        .collect::<Vec<_>>();
    output.push_str("fn native_stream_class_name(class: NativeClass) -> Option<&'static str> { match native_class_layout(class) {\n");
    for (index, name) in &layouts {
        writeln!(output, "{index} => Some({name:?}),").unwrap();
    }
    output.push_str("_ => None } }\n");
    output.push_str("fn native_class_stream_static(class: NativeClass, key: &runtime::JsString) -> Option<NativeValue> { let mut current = Some(class); while let Some(class) = current { if let Some(value) = native_stream_class_name(class).and_then(|name| native_stream_static(name, key)) { return Some(value); } current = native_class_parent(class); } None }\n");
    if layouts.is_empty() {
        output.push_str(include_str!("node_stream_absent_support.rs"));
        return;
    }
    output.push_str("fn node_stream_new(kind: &'static str, args: Vec<NativeValue>) -> NativeValue { let stream = NativeValue::Instance(match kind {\n");
    for (index, name) in &layouts {
        writeln!(
            output,
            "{name:?} => instance_allocate_{index}(NativeClass({index})),"
        )
        .unwrap();
    }
    output.push_str("_ => unreachable!(\"a stream class\") }); native_node_stream_construct(&stream, kind, args); stream }\n");
    output.push_str(include_str!("node_stream_support.rs"));
    output.push_str(include_str!("node_readable_support.rs"));
    output.push_str(include_str!("node_stream_members_support.rs"));
    output.push_str(include_str!("node_pipeline_support.rs"));
    output.push_str(include_str!("node_file_stream_support.rs"));
    output.push_str(include_str!("node_zlib_stream_support.rs"));
}

pub(super) fn definitions(module: &Emission<'_>, output: &mut String) {
    global_class_definitions(module, output);
    if let Some(index) = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_TextEncoder")
    {
        writeln!(output, "fn native_is_text_encoder(value: &NativeValue) -> bool {{ matches!(value, NativeValue::Instance(object) if instance_is_{index}(object.clone())) }}").unwrap();
    } else {
        output.push_str("fn native_is_text_encoder(_: &NativeValue) -> bool { false }\n");
    }
    if let Some(index) = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_TextDecoder")
    {
        writeln!(output, "fn native_is_text_decoder(value: &NativeValue) -> bool {{ matches!(value, NativeValue::Instance(object) if instance_is_{index}(object.clone())) }}").unwrap();
    } else {
        output.push_str("fn native_is_text_decoder(_: &NativeValue) -> bool { false }\n");
    }
    output.push_str(include_str!("stack_capture_support.rs"));
    if module.classes.is_empty() {
        output.push_str("fn native_value_is_error(_: &NativeValue) -> bool { false }\nfn native_error_hides(_: &NativeValue, _: &runtime::JsString) -> bool { false }\nfn native_inspect_class(_: &NativeValue) -> Option<(String, Option<String>)> { None }\nfn native_inspect_error_constructor(_: &NativeValue) -> bool { false }\nfn native_inspect_instance_constructor(_: &NativeValue) -> Option<String> { None }\nfn native_inspect_foreign(value: &NativeValue) -> Option<String> { native_inspect_foreign_value(value) }\nfn native_boxed_payload(_: &NativeValue) -> Option<(&'static str, NativeValue)> { None }\n");
    } else {
        output.push_str(include_str!("instance_errors_support.rs"));
        output.push_str(include_str!("inspect_instances_support.rs"));
        output.push_str("fn native_inspect_builtin_class(class: NativeClass) -> Option<&'static str> { match native_class_layout(class) {\n");
        for (index, class) in module.classes.iter().enumerate() {
            if class.name.starts_with("native_boxed_")
                || class.name.starts_with("native_builtin_")
                    && class.name != "native_builtin_FunctionBase"
            {
                writeln!(output, "{index} => Some({:?}),", class.js_name).unwrap();
            }
        }
        output.push_str("_ => None } }\n");
        output.push_str("fn native_boxed_payload(value: &NativeValue) -> Option<(&'static str, NativeValue)> { let class = native_inspect_builtin_ancestor(value)?;\n");
        for global in &module.globals {
            let Some(name) = global.id.strip_prefix("%g.boxed.") else {
                continue;
            };
            let (group, slot) = module.storage.slot(&global.id);
            writeln!(output, "if class == {name:?} {{ let table = native_global_read(&GLOBAL_{group}, {slot}, \"boxed values\"); return Some(({name:?}, native_weak_map_invoke(&NativeValue::Instance(table.into()), \"get\", std::slice::from_ref(value))?)); }}").unwrap();
        }
        output.push_str("let _ = class; None }\n");
    }
    if let Some(index) = module
        .classes
        .iter()
        .position(|class| class.name == "%Error")
    {
        writeln!(output, "fn native_stack_option(name: &str) -> Option<NativeValue> {{ native_class_get(NativeClass({index}), &runtime::string(name)) }}").unwrap();
    } else {
        output.push_str("fn native_stack_option(_: &str) -> Option<NativeValue> { None }\n");
    }
    output.push_str(
        "fn native_stack_exclusion(index: usize) -> Option<&'static str> { match index {\n",
    );
    if module.capture_frames {
        for (index, function) in module.functions.iter().enumerate() {
            if !function.name.starts_with("native_") {
                writeln!(output, "{index} => Some({:?}),", function.name).unwrap();
            }
        }
    }
    output.push_str("_ => None } }\n");
    if module.classes.iter().any(|class| class.name == "%Error") {
        output.push_str(r#"
fn native_suppressed_error_init(object: &runtime::Gc<NativeInstance>, args: &[NativeValue]) {
    let message = args.get(2).filter(|value| !matches!(value, NativeValue::Undefined))
        .map(|value| NativeValue::String(native_value_string(value.clone())));
    object.with_mut(|data| {
        let error = data.error.as_mut().expect("validated Error receiver");
        if let Some(message) = message { error.message = message; }
        for (index, name) in ["error", "suppressed"].into_iter().enumerate() {
            native_error_define(error, name, args.get(index).cloned().unwrap_or(NativeValue::Undefined));
        }
    });
}
"#);
    }
    output.push_str("fn native_builtin_error_call(callee: &NativeValue, args: &[NativeValue]) -> Option<NativeValue> {\n");
    if module.classes.iter().any(|class| class.name == "%Error") {
        output.push_str("let class = native_value_class(callee)?; let object = match class.0 {\n");
        for (index, _) in module
            .classes
            .iter()
            .enumerate()
            .filter(|(_, class)| class.runtime)
        {
            writeln!(output, "{index} => instance_allocate_{index}(class),").unwrap();
        }
        output.push_str(r#"_ => return None,
        };
        if native_class_js_name(class) == "SuppressedError" {
            native_suppressed_error_init(&object, args);
            runtime::error_capture_stack_gc(&object, None);
            return Some(NativeValue::Instance(object));
        }
        if let Some(message) = args.first().filter(|v| !matches!(v, NativeValue::Undefined)) {
            let text = native_value_string(message.clone());
            object.with_mut(|data| data.error.as_mut().unwrap().message = NativeValue::String(text));
        }
        if let Some(options) = args.get(1)
            && matches!(options, NativeValue::Record(..) | NativeValue::Object(_))
            && native_value_has_key(options.clone(), runtime::string("cause")) {
            let cause = native_value_get(options.clone(), runtime::string("cause"));
            object.with_mut(|data| native_error_define(data.error.as_mut().unwrap(), "cause", cause));
        }
        runtime::error_capture_stack_gc(&object, None);
        Some(NativeValue::Instance(object))
        "#);
    } else {
        output.push_str("None");
    }
    output.push_str("}\n");
    output.push_str("fn native_instance_builtin_tag(value: &NativeValue) -> Option<&'static str> { match value {\n");
    for (name, tag) in [
        ("native_builtin_WeakMap", "WeakMap"),
        ("native_builtin_WeakSet", "WeakSet"),
    ] {
        if let Some(index) = module.classes.iter().position(|class| class.name == name) {
            writeln!(output, "NativeValue::Instance(object) if instance_is_{index}(object.clone()) => Some({tag:?}),").unwrap();
        }
    }
    output.push_str("_ => None } }\n");
    if let Some(index) = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_WeakMap")
    {
        writeln!(output, "fn native_new_weak_map() -> NativeValue {{ NativeValue::Instance(instance_allocate_{index}(NativeClass({index}))) }}").unwrap();
    } else {
        output.push_str("fn native_new_weak_map() -> NativeValue { runtime::throw_type_error(\"WeakMap storage not available\".into()) }\n");
    }
    if let Some(index) = module
        .classes
        .iter()
        .position(|class| class.name == "native_builtin_WeakSet")
    {
        let field = field_name("[[WeakSetData]]");
        writeln!(output, "fn native_weak_set_table(value: &NativeValue) -> Option<NativeValue> {{ match value {{ NativeValue::Instance(object) if instance_is_{index}(object.clone()) => Some(instance_get_{index}_{field}(object.clone())), _ => None }} }}").unwrap();
        writeln!(output, "fn native_new_weak_set() -> NativeValue {{ let object = instance_allocate_{index}(NativeClass({index})); instance_set_{index}_{field}(object.clone(), native_new_weak_map()); NativeValue::Instance(object) }}").unwrap();
    } else {
        output.push_str(
            "fn native_weak_set_table(_: &NativeValue) -> Option<NativeValue> { None }\nfn native_new_weak_set() -> NativeValue { runtime::throw_type_error(\"WeakSet storage not available\".into()) }\n",
        );
    }
    if module.classes.is_empty() {
        output.push_str("fn native_weak_set_invoke(_: &NativeValue, _: &str, _: &[NativeValue]) -> Option<NativeValue> { None }\n");
        output.push_str("fn native_value_instanceof_ordinary(value: NativeValue, constructor: NativeValue) -> bool { if let Some(result) = native_builtin_instanceof(&value, &constructor) { return result; } if !native_value_is_function(&constructor) { native_instanceof_not_callable(&constructor) } native_ordinary_instanceof(&value, &constructor) }\nfn native_instanceof_not_callable(constructor: &NativeValue) -> ! { if native_value_test(constructor, \"objectInstance\") { runtime::throw_type_error(\"Right-hand side of 'instanceof' is not callable\".into()) } else { runtime::throw_type_error(\"Right-hand side of 'instanceof' is not an object\".into()) } }\n");
        output.push_str("fn native_dom_event_method(_: &NativeValue, _: &str) -> bool { false }\nfn native_dom_event_invoke(_: &NativeValue, _: &str) -> Option<NativeValue> { None }\n");
        output.push_str("fn native_value_error_string(_: &NativeValue) -> Option<runtime::JsString> { None }\nfn native_value_is_instance(_: &NativeValue) -> bool { false }
");
        output.push_str(include_str!("node_stream_absent_support.rs"));
        // A program without class layouts cannot contain a native WeakMap instance.
        output.push_str("fn native_weak_map_owner(_: &NativeValue) -> Option<()> { None }\nfn native_weak_map_invoke(_: &NativeValue, _: &str, _: &[NativeValue]) -> Option<NativeValue> { None }\n");
        output.push_str("fn native_emitter_method(_: &NativeValue, _: &str) -> bool { false }\nfn native_emitter_invoke(_: &NativeValue, _: &str, _: &[NativeValue]) -> Option<NativeValue> { None }\nfn native_emitter_property(_: &NativeValue, _: &runtime::JsString) -> Option<NativeValue> { None }\nfn native_emitter_method_name(_: u8) -> &'static str { \"emit\" }\n");
        output.push_str(
            "fn native_instance_error_names(_: &NativeValue, _: &mut Vec<runtime::JsString>) {}\n",
        );
        output.push_str("fn native_set_instance_class_prototype(value: NativeValue, _: &NativeValue) -> NativeValue { value }\n");
        output.push_str("fn native_emitter_invoke_impl(_: &NativeValue, _: &str, _: &[NativeValue], _: bool) -> Option<NativeValue> { None }\n");
        output.push_str("fn native_is_event_emitter_prototype_value(_: &runtime::Gc<NativeRecordData>) -> bool { false }\n");
        output.push_str("fn native_value_own_static(_: &NativeValue, _: &runtime::JsString) -> bool { false }\nfn native_value_has_static(_: &NativeValue, _: &runtime::JsString) -> bool { false }\nfn native_class_static_set(_: &NativeValue, _: &runtime::JsString, _: &NativeValue) -> bool { false }\n");
        return;
    }
    class_statics(module, output);
    output.push_str(include_str!("emitter_dynamic_support.rs"));
    output.push_str("fn native_is_event_emitter_prototype_value(object: &runtime::Gc<NativeRecordData>) -> bool { native_is_event_emitter_prototype(object) }\n");
    output.push_str(include_str!("dom_event_support.rs"));
    stream_classes(module, output);
    // Supported definitions execute once at module scope; aliases retain the
    // same index and therefore the same owning data properties.
    output.push_str("#[derive(Clone, Copy, PartialEq)]\nstruct NativeClass(usize);\nimpl NativeTrace for NativeClass { fn trace_native(&self, _: &mut runtime::Tracer<'_>) {} }\nimpl runtime::ArrayElement for NativeClass {}\n");
    output.push_str("thread_local! { static CLASS_PARENT_OVERRIDES: std::cell::RefCell<Vec<Option<NativeClass>>> = const { std::cell::RefCell::new(Vec::new()) }; }\nfn native_class_set_parent(class: NativeClass, parent: NativeClass) { CLASS_PARENT_OVERRIDES.with(|slots| { let mut slots = slots.borrow_mut(); if slots.len() <= class.0 { slots.resize_with(class.0 + 1, || None); } slots[class.0] = Some(parent); }); }\n");
    let static_count = module.classes.len();
    writeln!(output, "#[derive(Clone)] enum NativeClassCapture {{ Value(NativeValue), Live(std::rc::Rc<dyn Fn() -> NativeValue>), Mutable(std::rc::Rc<dyn Fn() -> NativeValue>, std::rc::Rc<dyn Fn(NativeValue)>) }}\nstruct DynamicClassData {{ layout: usize, parent: Option<NativeClass>, captures: Vec<NativeClassCapture> }}\nthread_local! {{ static CLASS_PROPERTIES: std::cell::RefCell<Vec<Option<runtime::Gc<NativeRecordData>>>> = const {{ std::cell::RefCell::new(Vec::new()) }}; static DYNAMIC_CLASSES: std::cell::RefCell<Vec<DynamicClassData>> = const {{ std::cell::RefCell::new(Vec::new()) }}; static CLASS_PROTOTYPE_PROPERTIES: std::cell::RefCell<Vec<Vec<(runtime::JsString, NativeValue)>>> = const {{ std::cell::RefCell::new(Vec::new()) }}; }}\nfn native_class_prototype_set(class: NativeClass, key: runtime::JsString, value: NativeValue) {{ CLASS_PROTOTYPE_PROPERTIES.with(|slots| {{ let mut slots = slots.borrow_mut(); if slots.len() <= class.0 {{ slots.resize_with(class.0 + 1, Vec::new); }} let entries = &mut slots[class.0]; if let Some(entry) = entries.iter_mut().find(|(name, _)| *name == key) {{ entry.1 = value; }} else {{ entries.push((key, value)); }} }}) }}\nfn native_class_prototype_get(class: NativeClass, key: &runtime::JsString) -> Option<NativeValue> {{ let mut current = Some(class); while let Some(class) = current {{ if let Some(value) = CLASS_PROTOTYPE_PROPERTIES.with(|slots| slots.borrow().get(class.0).and_then(|entries| entries.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()))) {{ return Some(value); }} current = native_class_parent(class); }} None }}\nfn native_class_properties(class: NativeClass) -> runtime::Gc<NativeRecordData> {{ CLASS_PROPERTIES.with(|slots| {{ let mut slots = slots.borrow_mut(); if slots.len() <= class.0 {{ slots.resize_with(class.0 + 1, || None); }} slots[class.0].get_or_insert_with(|| runtime::Gc::new(NativeRecordData {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }})).clone() }}) }}\nfn native_class_create(layout: usize, parent: Option<NativeClass>, captures: Vec<NativeClassCapture>) -> NativeClass {{ DYNAMIC_CLASSES.with(|classes| {{ let mut classes = classes.borrow_mut(); let identity = {static_count} + classes.len(); classes.push(DynamicClassData {{ layout, parent, captures }}); NativeClass(identity) }}) }}\nfn native_class_layout(class: NativeClass) -> usize {{ if class.0 < {static_count} {{ class.0 }} else {{ DYNAMIC_CLASSES.with(|classes| classes.borrow()[class.0 - {static_count}].layout) }} }}\nfn native_class_captures(class: NativeClass) -> Vec<NativeValue> {{ if class.0 < {static_count} {{ Vec::new() }} else {{ let captures = DYNAMIC_CLASSES.with(|classes| classes.borrow()[class.0 - {static_count}].captures.clone()); captures.into_iter().map(|capture| match capture {{ NativeClassCapture::Value(value) => value, NativeClassCapture::Live(read) => read(), NativeClassCapture::Mutable(read, _) => read() }}).collect() }} }}\nfn clear_class_storage() {{ NATIVE_EVENT_EMITTER_PROTOTYPE.with(|slot| *slot.borrow_mut() = None); CLASS_PROPERTIES.with(|slots| slots.borrow_mut().clear()); CLASS_PROTOTYPE_PROPERTIES.with(|slots| slots.borrow_mut().clear()); CLASS_PARENT_OVERRIDES.with(|slots| slots.borrow_mut().clear()); DYNAMIC_CLASSES.with(|classes| classes.borrow_mut().clear()); }}\nfn native_class_parent(class: NativeClass) -> Option<NativeClass> {{ if class.0 >= {static_count} {{ return DYNAMIC_CLASSES.with(|classes| classes.borrow()[class.0 - {static_count}].parent); }} if let Some(parent) = CLASS_PARENT_OVERRIDES.with(|slots| slots.borrow().get(class.0).copied().flatten()) {{ return Some(parent); }} match class.0 {{").unwrap();
    for (index, class) in module.classes.iter().enumerate() {
        if let Some(base) = &class.base
            && let Some(parent) = module
                .classes
                .iter()
                .position(|candidate| &candidate.name == base)
        {
            writeln!(output, "{index} => Some(NativeClass({parent})),").unwrap();
        }
    }
    output.push_str("_ => None } }\nfn native_class_get(class: NativeClass, key: &runtime::JsString) -> Option<NativeValue> { let mut current = Some(class); while let Some(class) = current { let properties = native_class_properties(class); if let Some(value) = properties.with(|data| data.entries.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone())) { if let Some(runtime::OrdinaryProperty::Data(property)) = native_getter_lookup(&NativeValue::Object(properties.clone()), key) { return Some(property.value); } return Some(value); } current = native_class_parent(class); } None }\nfn native_class_symbol_define(class: NativeClass, key: runtime::JsSymbol, value: NativeValue) { let properties = native_class_properties(class); properties.with_mut(|data| { let table = data.symbol_properties.get_or_insert_with(runtime::DataPropertyTable::new); table.define(runtime::PropertyKey::Symbol(key), &runtime::DataDescriptor { value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true) }, true, NativeValue::Undefined, native_value_eq).unwrap_or_else(|_| runtime::throw_type_error(\"Cannot redefine class symbol method\".into())); }); }\nfn native_class_symbol_get(class: NativeClass, key: &runtime::JsSymbol) -> Option<NativeValue> { let mut current = Some(class); while let Some(class) = current { let properties = native_class_properties(class); if let Some(value) = properties.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key.clone()))).map(|property| property.value.clone())) { return Some(value); } current = native_class_parent(class); } None }\n");
    // Source-declared instance methods per class layout, so EventEmitter
    // fast paths yield to a subclass's own `on`/`emit` override.
    output.push_str(
        "fn native_class_own_methods(layout: usize) -> &'static [&'static str] { match layout {
",
    );
    for (index, class) in module.classes.iter().enumerate() {
        if class.method_names.is_empty() {
            continue;
        }
        let names = class
            .method_names
            .iter()
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(output, "{index} => &[{names}],").unwrap();
    }
    output.push_str("_ => &[] } }
fn native_class_has_method(class: NativeClass, name: &str) -> bool { let mut current = Some(class); while let Some(class) = current { if native_class_own_methods(native_class_layout(class)).contains(&name) { return true; } current = native_class_parent(class); } false }
");
    output.push_str("thread_local! { static CLASS_STATIC_SYMBOLS: std::cell::RefCell<Vec<Option<runtime::Gc<NativeRecordData>>>> = const { std::cell::RefCell::new(Vec::new()) }; }\nfn native_class_static_symbols(class: NativeClass) -> runtime::Gc<NativeRecordData> { CLASS_STATIC_SYMBOLS.with(|slots| { let mut slots = slots.borrow_mut(); if slots.len() <= class.0 { slots.resize_with(class.0 + 1, || None); } slots[class.0].get_or_insert_with(|| runtime::Gc::new(NativeRecordData { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() })).clone() }) }\nfn native_class_static_symbol_define(class: NativeClass, key: runtime::JsSymbol, value: NativeValue) { let properties = native_class_static_symbols(class); properties.with_mut(|data| { let table = data.symbol_properties.get_or_insert_with(runtime::DataPropertyTable::new); table.define(runtime::PropertyKey::Symbol(key), &runtime::DataDescriptor { value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true) }, true, NativeValue::Undefined, native_value_eq).unwrap_or_else(|_| runtime::throw_type_error(\"Cannot redefine static class symbol method\".into())); }); }\nfn native_class_static_symbol_get(class: NativeClass, key: &runtime::JsSymbol) -> Option<NativeValue> { let mut current = Some(class); while let Some(class) = current { let properties = native_class_static_symbols(class); if let Some(value) = properties.with(|data| data.symbol_properties.as_ref().and_then(|table| table.get(&runtime::PropertyKey::Symbol(key.clone()))).map(|property| property.value.clone())) { return Some(value); } current = native_class_parent(class); } None }\n");
    output.push_str("fn native_value_error_string(value: &NativeValue) -> Option<runtime::JsString> { match value { NativeValue::Instance(object) if object.with(|o| o.error.is_some()) => Some(error_string(object.clone())), _ => None } }\nfn native_value_is_instance(value: &NativeValue) -> bool { matches!(value, NativeValue::Instance(_)) }\n");
    output.push_str("fn native_runtime_error_class(class: NativeClass) -> bool { matches!(native_class_layout(class), usize::MAX");
    for (index, class) in module.classes.iter().enumerate() {
        if class.runtime {
            write!(output, " | {index}").unwrap();
        }
    }
    output.push_str(") }\n");
    output.push_str("fn native_error_builtin_name(class: NativeClass) -> &'static str { let mut current = Some(class); while let Some(candidate) = current { if native_runtime_error_class(candidate) { return native_class_js_name(candidate); } current = native_class_parent(candidate); } \"Error\" }\n");
    output.push_str("fn native_class_is_error(class: NativeClass) -> bool { matches!(native_class_layout(class), usize::MAX");
    for (index, class) in module.classes.iter().enumerate() {
        if class.name == "%Error" {
            write!(output, " | {index}").unwrap();
        }
    }
    output.push_str(
        ") }
",
    );
    output.push_str("fn native_class_is_event_emitter(class: NativeClass) -> bool { matches!(native_class_layout(class), usize::MAX");
    for (index, class) in module.classes.iter().enumerate() {
        if class.name == "native_builtin_EventEmitter" {
            write!(output, " | {index}").unwrap();
        }
    }
    output.push_str(
        ") }
",
    );
    output.push_str("fn native_class_is_weak_map(class: NativeClass) -> bool { matches!(native_class_layout(class), usize::MAX");
    for (index, class) in module.classes.iter().enumerate() {
        if class.name == "native_builtin_WeakMap" {
            write!(output, " | {index}").unwrap();
        }
    }
    output.push_str(
        ") }
",
    );
    // `Klass.name` / `instance.constructor.name`: the JavaScript class name.
    output.push_str("fn native_class_js_name(class: NativeClass) -> &'static str { match native_class_layout(class) {
");
    for (index, class) in module.classes.iter().enumerate() {
        writeln!(output, "{index} => {:?},", class.js_name).unwrap();
    }
    output.push_str(
        "_ => \"\" } }
",
    );
    output.push_str("fn native_instance_method_class(mut class: NativeClass, owner: usize) -> usize { loop { if native_class_layout(class) == owner { return class.0; } match native_class_parent(class) { Some(parent) => class = parent, None => return class.0 } } }\n");
    output.push_str("fn native_class_brand_get(class: NativeClass, key: &runtime::JsSymbol) -> bool { let mut current = Some(class); while let Some(class) = current { match native_class_layout(class) {\n");
    for (index, class) in module.classes.iter().enumerate() {
        if let Some(brand) = &class.symbol_brand {
            writeln!(output, "{index} if runtime::symbol_ptr_eq(key, &runtime::symbol_for(&runtime::string({brand:?}))) => return true,").unwrap();
        }
    }
    output.push_str("_ => {} } current = native_class_parent(class); } false }\nfn native_class_instanceof(value: NativeValue, class: NativeClass) -> bool { if native_class_is_event_emitter(class) && native_ordinary_emitter_object(&value).is_some() { return true; } if native_class_is_error(class) && native_ordinary_error_object(&value) { return true; } let mut current = Some(class); while let Some(candidate) = current { match native_class_layout(candidate) {\n");
    for (index, class) in module.classes.iter().enumerate() {
        if let Some(brand) = &class.symbol_brand {
            writeln!(output, "{index} => return match value {{ NativeValue::Instance(_) | NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::Callable(_) => matches!(native_value_symbol_get(value, runtime::symbol_for(&runtime::string({brand:?}))), NativeValue::Boolean(true)), _ => false }},").unwrap();
        }
    }
    output.push_str("_ => {} } current = native_class_parent(candidate); } match value { NativeValue::Instance(object) => { let mut current = Some(object.with(|object| object.class)); while let Some(candidate) = current { if candidate == class { return true; } current = native_class_parent(candidate); } false }, NativeValue::Object(object) | NativeValue::Record(_, object) => native_class_prototype_linked(object, class), _ => false } }\n");
    // An ordinary object is an instance when its prototype chain holds the
    // class's prototype object. Nothing links to one that no code has read.
    output.push_str(r#"fn native_class_prototype_linked(object: runtime::Gc<NativeRecordData>, class: NativeClass) -> bool {
    if let Some(instance) = native_inherited_instance(&NativeValue::Object(object.clone())) {
        return native_class_instanceof(instance, class);
    }
    native_prototype_chain_holds(&object, &native_class_properties(class))
}
fn native_instance_class_value(value: &NativeValue) -> NativeClass {
    match value {
        NativeValue::Instance(object) => object.with(|object| object.class),
        _ => unreachable!("class instance"),
    }
}
/// The prototype of a class instance is the one of its class.
fn native_set_instance_class_prototype(value: NativeValue, prototype: &NativeValue) -> NativeValue {
    let properties = native_class_properties(native_instance_class_value(&value));
    let current = properties.with(|data| data.entries.iter().find(|(key, _)| key == "prototype").map(|(_, value)| value.clone()));
    if current.is_some_and(|current| native_value_eq(&current, prototype)) { return value; }
    runtime::throw_error_code("js-rust JSR1031: changing the prototype of a class instance is not ported".into(), "JSR1031")
}
/// A constructor sets the prototype of `this` to its own class's prototype.
/// The instance keeps it unless its class is a subclass that sets its own.
fn native_repair_instance_prototype(value: NativeValue, repairs: fn(usize) -> bool) -> NativeValue {
    if repairs(native_class_layout(native_instance_class_value(&value))) { return value; }
    runtime::throw_error_code("js-rust JSR1031: a subclass instance that keeps its base class's prototype is not ported".into(), "JSR1031")
}
"#);
    let constructors = module
        .classes
        .iter()
        .map(|class| {
            let ty = Type::Classval {
                class_name: class.name.clone(),
            };
            let id = module.value_type_id(&ty);
            format!("NativeValue::V{id}(class) => class,")
        })
        .collect::<String>();
    output.push_str(r#"
fn native_value_instanceof_ordinary(value: NativeValue, constructor: NativeValue) -> bool {
    if let Some(instance) = native_inherited_instance(&value)
        && native_value_instanceof_ordinary(instance, constructor.clone())
    {
        return true;
    }
    if let Some(class) = native_value_class(&constructor)
        && let Some(hook) = native_class_static_symbol_get(class, &runtime::symbol_well_known(runtime::WellKnownSymbol::HasInstance))
        && !matches!(hook, NativeValue::Null | NativeValue::Undefined)
    {
        let result = native_value_call_with_this(hook, constructor, vec![value], "Symbol.hasInstance");
        return native_value_test(&result, "truthy");
    }
    // An object that a constructor function made for `util.inherits`, or
    // `Object.create(Class.prototype)`, inherits from the prototype object.
    if let NativeValue::Object(object) | NativeValue::Record(_, object) = &value
        && let Some(class) = native_value_class(&constructor)
        && let Some(first) = native_instance_prototype(object)
    {
        if native_stream_class_name(class) == Some("Writable") && native_value_has_writable_state(&value) {
            return true;
        }
        let prototype = native_value_get(constructor.clone(), runtime::string("prototype"));
        let mut current = Some(first);
        while let Some(value) = current {
            if native_value_eq(&value, &prototype) {
                return true;
            }
            let (NativeValue::Object(object) | NativeValue::Record(_, object)) = &value else { break };
            current = native_instance_prototype(object);
        }
    }
"#);
    writeln!(output, "if let Some(result) = native_builtin_instanceof(&value, &constructor) {{ return result; }} let target = match constructor {{ {constructors} other if native_value_is_function(&other) => return match &value {{ NativeValue::Instance(object) => native_class_foreign_instance(object.with(|object| object.class), &other), _ => native_ordinary_instanceof(&value, &other) }}, other => native_instanceof_not_callable(&other), }}; native_class_instanceof(value, target) }}\nfn native_instanceof_not_callable(constructor: &NativeValue) -> ! {{ if native_value_test(constructor, \"objectInstance\") {{ runtime::throw_type_error(\"Right-hand side of 'instanceof' is not callable\".into()) }} else {{ runtime::throw_type_error(\"Right-hand side of 'instanceof' is not an object\".into()) }} }}").unwrap();
    writeln!(output, "fn native_class_capture(class: NativeClass, index: usize) -> NativeValue {{ let capture = DYNAMIC_CLASSES.with(|classes| classes.borrow()[class.0 - {static_count}].captures[index].clone()); match capture {{ NativeClassCapture::Value(value) => value, NativeClassCapture::Live(read) => read(), NativeClassCapture::Mutable(read, _) => read() }} }}\nfn native_class_capture_set(class: NativeClass, index: usize, value: NativeValue) -> NativeValue {{ let capture = DYNAMIC_CLASSES.with(|classes| classes.borrow()[class.0 - {static_count}].captures[index].clone()); match capture {{ NativeClassCapture::Mutable(_, write) => {{ write(value.clone()); value }}, _ => runtime::throw_type_error(\"Assignment to immutable class capture\".into()) }} }}").unwrap();
    writeln!(output, "fn native_class_capture_bindings(class: NativeClass) -> Vec<NativeClassCapture> {{ if class.0 < {static_count} {{ Vec::new() }} else {{ DYNAMIC_CLASSES.with(|classes| classes.borrow()[class.0 - {static_count}].captures.clone()) }} }}\nfn native_class_capture_value(capture: &NativeClassCapture) -> NativeValue {{ match capture {{ NativeClassCapture::Value(value) => value.clone(), NativeClassCapture::Live(read) => read(), NativeClassCapture::Mutable(read, _) => read() }} }}").unwrap();
    output.push_str("struct NativeErrorData { name: NativeValue, message: NativeValue, own: Vec<(runtime::JsString, NativeValue)>, hidden: Vec<&'static str> }\nstruct NativeInstance { kind: usize, class: NativeClass, error: Option<NativeErrorData>, emitter: Option<runtime::JsEventEmitter<NativeValue>>, dom_target: Option<runtime::JsDomTarget<NativeValue>>, dom_event: Option<runtime::JsDomEvent<NativeValue>>, ");
    let streams = has_streams(module);
    if streams {
        output.push_str("stream: Option<NodeStreamRef>, ");
    }
    output.push_str("symbol_properties: Option<runtime::DataPropertyTable<NativeValue>>, own_keys: Vec<runtime::JsString>, fields: NativeInstanceFields }\nenum NativeInstanceFields {\n");
    // Classes with the same fields share one struct. Each struct traces and
    // clears itself, so no function grows with the fields of every class.
    let mut shapes = std::collections::BTreeMap::new();
    let mut structs = String::new();
    for (index, class) in module.classes.iter().enumerate() {
        let fields = class
            .fields
            .iter()
            .skip(module.class_header_len(class))
            .map(|field| {
                (
                    field_name(&field.name),
                    rust_type(field.r#type.clone(), module),
                )
            })
            .collect::<Vec<_>>();
        let next = shapes.len();
        let shape = *shapes.entry(fields).or_insert_with_key(|fields| {
            instance_fields(next, fields, &mut structs);
            next
        });
        writeln!(output, "C{index}(NativeInstanceFields{shape}),").unwrap();
    }
    writeln!(output, "}}\n{structs}").unwrap();
    output.push_str("impl runtime::Trace for NativeInstance { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { if let Some(error) = &self.error { for (_, value) in &error.own { value.trace_native(tracer); } } if let Some(emitter) = &self.emitter { tracer.edge(emitter); } if let Some(target) = &self.dom_target { tracer.edge(target); } if let Some(event) = &self.dom_event { tracer.edge(event); } ");
    if streams {
        output.push_str("if let Some(stream) = &self.stream { tracer.edge(stream); } ");
    }
    output.push_str("if let Some(properties) = &self.symbol_properties { properties.trace_values(|value| value.trace_native(tracer)); } match &self.fields {\n");
    for index in 0..module.classes.len() {
        writeln!(
            output,
            "NativeInstanceFields::C{index}(fields) => fields.trace(tracer),"
        )
        .unwrap();
    }
    output.push_str("} } }\nimpl runtime::ClearEdges for NativeInstance { fn clear_edges(&mut self) { if let Some(error) = &mut self.error { error.own.clear(); } self.emitter = None; self.dom_target = None; self.dom_event = None; ");
    if streams {
        output.push_str("self.stream = None; ");
    }
    output.push_str(
        "self.symbol_properties = None; self.own_keys.clear(); match &mut self.fields {\n",
    );
    for index in 0..module.classes.len() {
        writeln!(
            output,
            "NativeInstanceFields::C{index}(fields) => fields.clear(),"
        )
        .unwrap();
    }
    output.push_str("} } }\n");
    output.push_str("fn native_instance_error_names(value: &NativeValue, keys: &mut Vec<runtime::JsString>) { if let NativeValue::Instance(object) = value && let Some(has_message) = object.with(|obj| obj.error.as_ref().map(|error| !matches!(error.message, NativeValue::Undefined))) { keys.retain(|k| k != \"stack\" && k != \"message\"); keys.insert(0, runtime::string(\"stack\")); if has_message { keys.insert(1, runtime::string(\"message\")); } } }\n");
    output.push_str("fn native_instance_own_keys(object: &runtime::Gc<NativeInstance>) -> Vec<runtime::JsString> { object.with(|object| { let mut keys: Vec<runtime::JsString> = object.error.as_ref().map(|error| error.own.iter().map(|(key, _)| key.clone()).collect()).unwrap_or_default(); for key in &object.own_keys { if !keys.contains(key) { keys.push(key.clone()); } } keys }) }\n");
    output.push_str("fn error_string(object: runtime::Gc<NativeInstance>) -> runtime::JsString { match object.with(|object| object.kind) {\n");
    for (index, class) in module.classes.iter().enumerate() {
        if !module.subclass(&class.name, "%Error") {
            continue;
        }
        if let Some(method) = module.method(&class.name, "toString") {
            if method.params.len() == 1 {
                let result = format!("{}(object.clone())", function_name(&method.name));
                let boxed = values::box_value(&method.return_type, &result, module);
                writeln!(output, "{index} => native_value_string({boxed}),").unwrap();
            } else {
                writeln!(output, "{index} => runtime::throw_type_error(\"Error.toString override needs zero source parameters and no class captures\".into()),").unwrap();
            }
        }
    }
    output.push_str("_ => object.with(|object| { let e = object.error.as_ref().expect(\"validated Error receiver\"); let name = if matches!(&e.name, NativeValue::Undefined) { runtime::string(\"Error\") } else { native_value_string(e.name.clone()) }; let message = if matches!(&e.message, NativeValue::Undefined) { runtime::JsString::default() } else { native_value_string(e.message.clone()) }; if name.is_empty() { message } else if message.is_empty() { name } else { runtime::string_concat(&runtime::string_concat(&name, &runtime::string(\": \")), &message) } }) } }\n");
    output.push_str("fn native_error_default_name(class: NativeClass) -> NativeValue { if let Some(name) = native_class_prototype_get(class, &runtime::string(\"name\")) { return name; } let mut current = Some(class); while let Some(candidate) = current { match native_class_layout(candidate) {
");
    for (index, class) in module.classes.iter().enumerate() {
        if class.runtime {
            writeln!(
                output,
                "{index} => return NativeValue::String(runtime::JsString::from({:?})),",
                class.js_name
            )
            .unwrap();
        }
    }
    output.push_str("_ => {} } current = native_class_parent(candidate); } NativeValue::String(runtime::string(\"Error\")) }
");
    for (index, class) in module.classes.iter().enumerate() {
        let mut builtin = class;
        while let Some(base) = &builtin.base {
            builtin = module.class(base).unwrap();
        }
        let error = if builtin.runtime {
            // Native subclasses inherit the builtin Error name, not their class
            // name. The runtime class chain decides: a prototype `name` set before
            // construction, else the nearest builtin Error class (a dynamic
            // parent such as TypeError chosen when the class was created).
            "Some(NativeErrorData { name: native_error_default_name(class), message: NativeValue::Undefined, own: Vec::new(), hidden: Vec::new() })".to_string()
        } else {
            "None".into()
        };
        // A stream lists the events that it knows before any other one.
        let events = ["Duplex", "Readable", "Writable"]
            .into_iter()
            .find(|name| module.subclass(&class.name, &format!("native_builtin_{name}")))
            .map(|name| format!("Some(runtime::emitter_new_shaped(node_stream_events({name:?})))"));
        let emitter = events.unwrap_or_else(|| {
            if module.subclass(&class.name, "native_builtin_EventEmitter") {
                "Some(runtime::emitter_new())".into()
            } else {
                "None".into()
            }
        });
        let dom_target = if module.subclass(&class.name, "native_builtin_EventTarget") {
            "Some(runtime::dom_target_new())"
        } else {
            "None"
        };
        let stream = if streams { "stream: None, " } else { "" };
        writeln!(output, "fn instance_allocate_{index}(class: NativeClass) -> runtime::Gc<NativeInstance> {{ debug_assert!(native_class_layout(class) == {index}); runtime::Gc::new(NativeInstance {{ kind: {index}, class, error: {error}, emitter: {emitter}, dom_target: {dom_target}, dom_event: None, {stream}symbol_properties: None, own_keys: Vec::new(), fields: NativeInstanceFields::C{index}(Default::default()) }}) }}").unwrap();
        let descendants = module
            .classes
            .iter()
            .enumerate()
            .filter(|(_, c)| module.subclass(&c.name, &class.name))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let kinds = descendants
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(" | ");
        // A Duplex is an instance of Writable, which it does not extend.
        let fallback = if class.name == "native_builtin_Writable" {
            "object.with(native_stream_is_writable)"
        } else {
            "false"
        };
        // Static layouts answer directly; a dynamic class whose runtime parent
        // was chosen at definition time (loop-selected heritage) is answered
        // by its runtime class chain.
        writeln!(output, "fn instance_is_{index}(object: runtime::Gc<NativeInstance>) -> bool {{ let (kind, class) = object.with(|object| (object.kind, object.class)); if matches!(kind, {kinds}) {{ return true; }} let mut current = native_class_parent(class); while let Some(candidate) = current {{ if native_class_layout(candidate) == {index} {{ return true; }} current = native_class_parent(candidate); }} {fallback} }}").unwrap();
        for field in class
            .fields
            .iter()
            .filter(|field| !field.name.starts_with('%'))
        {
            let name = field_name(&field.name);
            let ty = rust_type(field.r#type.clone(), module);
            if module.class_header_len(class) != 0
                && matches!(field.name.as_str(), "name" | "message")
            {
                // Assigning `name` creates an own property that shadows every
                // prototype's. `message` is already own when the constructor
                // received one, and stays non-enumerable then.
                let own = if field.name == "name" {
                    "let key = runtime::JsString::from(\"name\"); if !object.own_keys.contains(&key) { object.own_keys.push(key); } "
                } else {
                    ""
                };
                writeln!(output, "fn instance_get_{index}_{name}(object: runtime::Gc<NativeInstance>) -> {ty} {{ object.with(|object| object.error.as_ref().expect(\"validated Error receiver\").{}.clone()) }}\nfn instance_set_{index}_{name}(object: runtime::Gc<NativeInstance>, value: {ty}) {{ object.with_mut(|object| {{ {own}object.error.as_mut().expect(\"validated Error receiver\").{} = value; }}); }}", field.name, field.name).unwrap();
                continue;
            }
            // A dynamic slot exists before the property does. Until then the
            // read continues at the prototype.
            let inherited = field.r#type == Type::Dyn && !field.name.starts_with("[[");
            let start = if inherited { "let own = " } else { "" };
            writeln!(output, "fn instance_get_{index}_{name}(object: runtime::Gc<NativeInstance>) -> {ty} {{ {start}object.with(|object| match &object.fields {{").unwrap();
            for descendant in &descendants {
                if inherited {
                    writeln!(
                        output,
                        "NativeInstanceFields::C{descendant}(fields) => fields.{name}.clone(),"
                    )
                    .unwrap();
                } else {
                    writeln!(output, "NativeInstanceFields::C{descendant}(fields) => fields.{name}.clone().unwrap_or_else(|| {}),", undefined(module, &field.r#type)).unwrap();
                }
            }
            output.push_str("_ => unreachable!(\"js-rust: invalid class receiver\"), })");
            if inherited {
                write!(
                    output,
                    "; own.unwrap_or_else(|| native_instance_inherited(object, {:?}))",
                    field.name
                )
                .unwrap();
            }
            output.push_str(" }\n");
            writeln!(output, "fn instance_set_{index}_{name}(object: runtime::Gc<NativeInstance>, value: {ty}) {{ object.with_mut(|object| {{ {} match &mut object.fields {{", own_key(&field.name)).unwrap();
            for descendant in &descendants {
                writeln!(
                    output,
                    "NativeInstanceFields::C{descendant}(fields) => fields.{name} = Some(value),"
                )
                .unwrap();
            }
            output.push_str("_ => unreachable!(\"js-rust: invalid class receiver\"), } }); }\n");
        }
    }
}

/// The struct that holds the fields of every class with one list of fields.
fn instance_fields(shape: usize, fields: &[(String, String)], output: &mut String) {
    writeln!(
        output,
        "#[derive(Default)]\nstruct NativeInstanceFields{shape} {{"
    )
    .unwrap();
    for (name, ty) in fields {
        writeln!(output, "{name}: Option<{ty}>,").unwrap();
    }
    let trace = fields
        .iter()
        .map(|(name, _)| {
            format!("if let Some(value) = &self.{name} {{ value.trace_native(tracer); }}\n")
        })
        .collect::<String>();
    let tracer = if fields.is_empty() { "_" } else { "tracer" };
    writeln!(output, "}}\nimpl NativeInstanceFields{shape} {{\nfn trace(&self, {tracer}: &mut runtime::Tracer<'_>) {{\n{trace}}}\nfn clear(&mut self) {{ *self = Self::default(); }}\n}}").unwrap();
}

/// Capture the original construction site before the Error escapes. Positions
/// in the source IR are byte offsets. JS columns count UTF-16 code units.
fn capture_site(loc: &crate::ir::Loc, function: &Function, module: &Emission<'_>) -> String {
    let frame = source_frame(loc, function, module);
    if frame.is_empty() {
        return frame;
    }
    format!("{{ let _site = {frame}; runtime::error_capture_stack_gc(&object, None); }}")
}

pub(super) fn frame_guard(function: &Function, module: &Emission<'_>) -> String {
    let frame = source_frame(&function.loc, function, module);
    if frame.is_empty() {
        return frame;
    }
    format!("let _source_frame = {frame};\n")
}

fn source_frame(loc: &crate::ir::Loc, function: &Function, module: &Emission<'_>) -> String {
    if !module.capture_errors {
        return String::new();
    }
    let Some(source) = module.source_text(&loc.file) else {
        return String::new();
    };
    let Ok(start) = usize::try_from(loc.start) else {
        return String::new();
    };
    let Some(rest) = source.text.get(start..) else {
        return String::new();
    };
    let offset = source.text.len() - rest.trim_start().len();
    let (line, column) = source.position(offset);
    let name = source
        .text
        .get(function.loc.start.max(0) as usize..)
        .and_then(|text| text.trim_start().split_once("function "))
        .filter(|(prefix, _)| prefix.len() < 24 && !prefix.contains(['{', ';']))
        .and_then(|(_, rest)| rest.split(['(', '<', ' ']).next())
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
        })
        .unwrap_or("");
    let name = module
        .function_names
        .get(&function.name)
        .map(|item| item.name.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(name);
    format!(
        "runtime::source_stack_push({:?}, {name:?}, {:?}, {line}, {column})",
        function.name, loc.file
    )
}

pub(super) fn expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    let class_index = |name: &str| module.class_index(name);
    Some(match value {
        Expr::VirtualCall {
            class_name,
            method,
            args,
            r#type,
            ..
        } => {
            let evaluate = args
                .iter()
                .enumerate()
                .map(|(index, arg)| format!("let arg{index} = {};", expr(arg, function, module)))
                .collect::<String>();
            let cases = module
                .classes
                .iter()
                .enumerate()
                .filter(|(_, class)| module.subclass(&class.name, class_name))
                .map(|(index, class)| {
                    let target = module
                        .method(&class.name, method)
                        .expect("validated inherited dispatch");
                    let arguments = target
                        .params
                        .iter()
                        .enumerate()
                        .map(|(argument, parameter)| {
                            if argument < args.len() {
                                let source = args[argument].ty();
                                if parameter.r#type == Type::Dyn && source != Type::Dyn {
                                    values::box_value(&source, &format!("arg{argument}"), module)
                                } else {
                                    format!("arg{argument}")
                                }
                            } else {
                                undefined(module, &parameter.r#type)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let call = format!("{}({arguments})", function_name(&target.name));
                    if *r#type == Type::Dyn && target.call_result() == Type::Void {
                        format!("{index} => {{ let _ = {call}; NativeValue::Undefined }},")
                    } else if *r#type == Type::Dyn && target.call_result() != Type::Dyn {
                        let result = values::box_value(&target.call_result(), &call, module);
                        format!("{index} => {result},")
                    } else if *r#type == Type::Void && target.call_result() != Type::Void {
                        format!("{index} => {{ let _ = {call}; () }},")
                    } else {
                        format!("{index} => {call},")
                    }
                })
                .collect::<String>();
            format!(
                "{{ {evaluate} let kind = arg0.with(|object| object.kind); match kind {{ {cases} _ => unreachable!(\"validated native method receiver\"), }} }}"
            )
        }
        Expr::ClassRef { class_name, .. } => format!("NativeClass({})", class_index(class_name)),
        Expr::ClassCreate {
            class_name,
            parent,
            captures,
            ..
        } => {
            let captures = captures
                .iter()
                .map(|capture| {
                    if let Some(shared) = shared_class_capture(capture, function, module) {
                        return shared;
                    }
                    let boxed = values::box_value(&capture.ty(), &expr(capture, function, module), module);
                    // Mutable lexical bindings are cells, and module bindings are
                    // global slots. The class retains the binding, not its value
                    // at definition time, including through a narrowing view.
                    let mut source = capture;
                    while let Expr::UnionNarrow { value, .. } | Expr::DynFrom { value, .. } | Expr::DynCheck { value, .. } | Expr::UnionWrap { value, .. } | Expr::UnionProject { value, .. } = source {
                        source = value;
                    }
                    if let Expr::VarRef { local_id, .. } = source {
                        if let Some(global) = module.global(local_id) {
                            if global.mutable {
                                // Reads may be narrowed at the capture site. A write
                                // must reconstruct the owning slot's full union tag.
                                let assigned = values::checked_value(&global.r#type, "value", module);
                                let write = storage::set_expression(module, global, &assigned);
                                return format!("NativeClassCapture::Mutable(std::rc::Rc::new(move || {boxed}), std::rc::Rc::new(move |value| {write}))");
                            }
                            return format!("NativeClassCapture::Live(std::rc::Rc::new(move || {boxed}))");
                        }
                        if let Some(local) = function.locals.iter().find(|local| local.id == *local_id && local.boxed) {
                            if local.mutable {
                                let assigned = values::checked_value(&local.r#type, "value", module);
                                return format!("{{ let {local_id} = {local_id}.clone(); let cell = {local_id}.clone(); NativeClassCapture::Mutable(std::rc::Rc::new(move || {boxed}), std::rc::Rc::new(move |value: NativeValue| native_cell_write(&cell, {assigned}))) }}");
                            }
                            return format!("{{ let {local_id} = {local_id}.clone(); NativeClassCapture::Live(std::rc::Rc::new(move || {boxed})) }}");
                        }
                    }
                    format!("NativeClassCapture::Value({boxed})")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let parent = parent
                .as_ref()
                .map(|parent| format!("Some({})", expr(parent, function, module)))
                .unwrap_or_else(|| "None".into());
            format!(
                "native_class_create({}, {parent}, vec![{captures}])",
                class_index(class_name)
            )
        }
        Expr::NewValue { args, .. } | Expr::New { args, .. } => {
            let class_name = match value {
                Expr::NewValue { callee, .. } => {
                    let Type::Classval { class_name } = callee.ty() else {
                        unreachable!()
                    };
                    class_name
                }
                Expr::New { class_name, .. } => class_name.clone(),
                _ => unreachable!(),
            };
            let index = class_index(&class_name);
            let class_value = if let Expr::NewValue { callee, .. } = value {
                format!(
                    "let class = {}; debug_assert!(native_class_layout(class) == {index});",
                    expr(callee, function, module)
                )
            } else {
                format!("let class = NativeClass({index});")
            };
            let evaluate = args
                .iter()
                .enumerate()
                .map(|(i, arg)| format!("let arg{i} = {};", expr(arg, function, module)))
                .collect::<String>();
            let args = (0..args.len())
                .map(|i| format!(", arg{i}"))
                .collect::<String>();
            let ctor = function_name(&format!("%{class_name}.constructor"));
            let constructor = module
                .functions
                .iter()
                .find(|function| function.name == format!("%{class_name}.constructor"))
                .expect("validated constructor");
            let lazy = constructor.params.last().is_some_and(|param| {
                lazy_constructor_capture(constructor, &param.local_id, module)
            });
            let captures = module.classes[index]
                .captures
                .iter()
                .enumerate()
                .map(|(capture, ty)| {
                    if lazy {
                        format!(", class_captures[{capture}].clone()")
                    } else {
                        format!(
                            ", {}",
                            values::checked_value(
                                ty,
                                &format!("class_captures[{capture}].clone()"),
                                module
                            )
                        )
                    }
                })
                .collect::<String>();
            let capture_reader = if lazy {
                "native_class_capture_bindings"
            } else {
                "native_class_captures"
            };
            let call = format!("{ctor}(object.clone(){args}{captures})");
            let result = if constructor.return_type == Type::Dyn {
                let boxed = values::box_value(&constructor.params[0].r#type, "object", module);
                format!(
                    "let result = {call}; if native_constructor_result_is_object(&result) {{ result }} else {{ {boxed} }}"
                )
            } else {
                format!("{call}; object")
            };
            format!(
                "{{ {class_value} {evaluate} let class_captures = {capture_reader}(class); let object = instance_allocate_{index}(class); {result} }}"
            )
        }
        Expr::FieldGet {
            obj,
            class_name,
            field,
            ..
        } => format!(
            "instance_get_{}_{}({})",
            class_index(class_name),
            field_name(field),
            expr(obj, function, module)
        ),
        Expr::Upcast { value, .. } => expr(value, function, module),
        Expr::Downcast {
            value,
            r#type: Type::Object { class_name },
            ..
        } => format!(
            "{{ let object = {}; if !instance_is_{}(object.clone()) {{ runtime::throw_type_error(\"invalid class projection\".into()); }} object }}",
            expr(value, function, module),
            class_index(class_name)
        ),
        Expr::InstanceOf {
            value, class_name, ..
        } => {
            if has_registry_brand(module, class_name) {
                format!(
                    "native_class_instanceof(NativeValue::Instance({}), NativeClass({}))",
                    expr(value, function, module),
                    class_index(class_name),
                )
            } else {
                format!(
                    "instance_is_{}({})",
                    class_index(class_name),
                    expr(value, function, module)
                )
            }
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "nodeStream.construct" => {
            let object = expr(&args[0], function, module);
            let kind = expr(&args[1], function, module);
            let options = args[2..]
                .iter()
                .map(|value| expr(value, function, module))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "native_node_stream_construct(&NativeValue::Instance({object}), {kind}.to_utf8_lossy().as_ref(), vec![{options}])"
            )
        }
        Expr::LibCall { r#fn, args, .. }
            if matches!(r#fn.as_str(), "dom.targetAdd" | "dom.targetRemove") =>
        {
            let owner = expr(&args[0], function, module);
            let name = expr(&args[1], function, module);
            let callback = expr(&args[2], function, module);
            let options = expr(&args[3], function, module);
            let adding = r#fn == "dom.targetAdd";
            format!(
                "{{ let owner = {owner}; let name = {name}; let callback = {callback}; let options = {options}; native_dom_target_listener(owner, name, callback, options, {adding}); }}"
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dom.targetDispatch" => {
            let owner = expr(&args[0], function, module);
            let event = expr(&args[1], function, module);
            format!(
                "{{ let owner = {owner}; let event = {event}; native_dom_target_dispatch(owner, event) }}"
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dom.eventNew" => {
            let index = class_index("native_builtin_Event");
            let name = expr(&args[0], function, module);
            let options = expr(&args[1], function, module);
            format!(
                "{{ let name = {name}; let options = {options}; if !matches!(options, NativeValue::Undefined | NativeValue::Null) && !native_value_test(&options, \"objectInstance\") {{ runtime::throw_type_error(\"Event options must be an object\".into()); }} let flag = |key| if matches!(options, NativeValue::Undefined | NativeValue::Null) {{ false }} else {{ native_value_test(&native_value_get(options.clone(), runtime::string(key)), \"truthy\") }}; let bubbles = flag(\"bubbles\"); let cancelable = flag(\"cancelable\"); let composed = flag(\"composed\"); let event = runtime::dom_event_new(name, bubbles, cancelable, composed); let object = instance_allocate_{index}(NativeClass({index})); object.with_mut(|object| object.dom_event = Some(event)); object }}"
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dom.eventGet" => {
            let object = expr(&args[0], function, module);
            let field = expr(&args[1], function, module);
            format!(
                "{{ let object = {object}; let key = {field}; native_dom_event_property(&object, &key).expect(\"validated Event property\") }}"
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dom.eventAction" => {
            let object = expr(&args[0], function, module);
            let Expr::StrLit { value: method, .. } = &args[1] else {
                unreachable!("validated Event method")
            };
            let operation = match method.as_str() {
                "preventDefault" => "dom_event_prevent_default",
                "stopPropagation" => "dom_event_stop_propagation",
                "stopImmediatePropagation" => "dom_event_stop_immediate",
                _ => unreachable!("validated Event method"),
            };
            format!(
                "{{ let object = {object}; let event = object.with(|object| object.dom_event.clone().expect(\"validated Event receiver\")); runtime::{operation}(&event); }}"
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn.starts_with("events.instance") => {
            let owner = expr(&args[0], function, module);
            let event = expr(&args[1], function, module);
            let event = if args[1].ty() == Type::String {
                format!("runtime::EmitterKey::String({event})")
            } else {
                format!("native_emitter_key(&{event})")
            };
            match r#fn.as_str() {
                "events.instanceOn"
                | "events.instancePrepend"
                | "events.instanceOnce"
                | "events.instancePrependOnce" => {
                    let callback = expr(&args[2], function, module);
                    let once = matches!(
                        r#fn.as_str(),
                        "events.instanceOnce" | "events.instancePrependOnce"
                    );
                    let prepend = matches!(
                        r#fn.as_str(),
                        "events.instancePrepend" | "events.instancePrependOnce"
                    );
                    format!(
                        "{{ let owner = {owner}; let event = {event}; let callback = {callback}; let emitter = owner.with(|object| object.emitter.clone().expect(\"validated EventEmitter owner\")); native_emitter_add(&NativeValue::Instance(owner.clone()), &emitter, event, callback, {once}, {prepend}); owner }}"
                    )
                }
                "events.instanceOff" => {
                    let callback = expr(&args[2], function, module);
                    format!(
                        "{{ let owner = {owner}; let event = {event}; let callback = {callback}; let emitter = owner.with(|object| object.emitter.clone().expect(\"validated EventEmitter owner\")); native_emitter_off(&NativeValue::Instance(owner.clone()), &emitter, event, callback); owner }}"
                    )
                }
                "events.instanceEmit" | "events.instanceEmitSpread" => {
                    let payloads = if r#fn == "events.instanceEmitSpread" {
                        format!(
                            "runtime::array_values(&{})",
                            expr(&args[2], function, module)
                        )
                    } else {
                        format!(
                            "vec![{}]",
                            args[2..]
                                .iter()
                                .map(|arg| expr(arg, function, module))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    format!(
                        "{{ let owner = {owner}; let event = {event}; let payloads = {payloads}; let emitter = owner.with(|object| object.emitter.clone().expect(\"validated EventEmitter owner\")); native_emitter_emit(&NativeValue::Instance(owner), &emitter, event, payloads) }}"
                    )
                }
                _ => unreachable!("validated native EventEmitter operation"),
            }
        }
        Expr::LibCall {
            r#fn, args, r#type, ..
        } if r#fn == "class.capture" => {
            let Expr::NumLit { value: capture, .. } = &args[1] else {
                unreachable!("validated class capture index")
            };
            let Expr::StrLit { value: owner, .. } = &args[2] else {
                unreachable!("validated class capture owner")
            };
            let capture = format!("native_class_capture(class, {})", *capture as usize);
            let checked = values::checked_value(r#type, &capture, module);
            format!(
                "{{ {} {checked} }}",
                capture_owner(&args[0], class_index(owner), function, module)
            )
        }
        Expr::LibCall {
            r#fn, args, r#type, ..
        } if r#fn == "class.captureSet" => {
            let Expr::NumLit { value: capture, .. } = &args[1] else {
                unreachable!("validated class capture index")
            };
            let Expr::StrLit { value: owner, .. } = &args[2] else {
                unreachable!("validated class capture owner")
            };
            let value = values::box_value(r#type, &expr(&args[3], function, module), module);
            let stored = format!(
                "native_class_capture_set(class, {}, value)",
                *capture as usize
            );
            let checked = values::checked_value(r#type, &stored, module);
            format!(
                "{{ let value = {value}; {} {checked} }}",
                capture_owner(&args[0], class_index(owner), function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.repairPrototype" => {
            let repairs = module
                .prototype_repairs
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(" | ");
            format!(
                "native_repair_instance_prototype({}, |layout| matches!(layout, {repairs}))",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "class.instanceConstructor" => {
            format!(
                "{}.with(|object| object.class)",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall {
            r#fn, args, r#type, ..
        } if r#fn == "class.lexicalConstructor" => {
            let Type::Classval { class_name } = r#type else {
                unreachable!("validated lexical class constructor")
            };
            format!(
                "{{ let mut class = {}.with(|object| object.class); while native_class_layout(class) != {} {{ class = native_class_parent(class).expect(\"validated lexical class ancestor\"); }} class }}",
                expr(&args[0], function, module),
                class_index(class_name)
            )
        }
        Expr::LibCall { r#fn, args, .. }
            if matches!(r#fn.as_str(), "dyn.classInstanceof" | "dyn.errInstanceof") =>
        {
            let Expr::StrLit { value, .. } = &args[1] else {
                unreachable!("validated class identity")
            };
            if has_registry_brand(module, value) {
                format!(
                    "native_class_instanceof({}, NativeClass({}))",
                    expr(&args[0], function, module),
                    class_index(value)
                )
            } else if value == "native_builtin_EventEmitter" {
                // pino's logger: an ordinary object inheriting
                // `EventEmitter.prototype` is an EventEmitter for instanceof.
                format!(
                    "match {} {{ NativeValue::Instance(object) => instance_is_{}(object), other => native_ordinary_emitter_object(&other).is_some() }}",
                    expr(&args[0], function, module),
                    class_index(value)
                )
            } else if value == "%Error" {
                // js-yaml's YAMLException: an ordinary object inheriting
                // `Error.prototype` is an Error for instanceof.
                format!(
                    "match {} {{ NativeValue::Instance(object) => instance_is_{}(object), other => native_ordinary_error_object(&other) }}",
                    expr(&args[0], function, module),
                    class_index(value)
                )
            } else {
                format!(
                    "match {} {{ NativeValue::Instance(object) => instance_is_{index}(object), NativeValue::Object(object) | NativeValue::Record(_, object) => native_class_prototype_linked(object, NativeClass({index})), _ => false }}",
                    expr(&args[0], function, module),
                    index = class_index(value)
                )
            }
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "dyn.valueInstanceof" => {
            format!(
                "native_value_instanceof({}, {})",
                expr(&args[0], function, module),
                expr(&args[1], function, module),
            )
        }
        Expr::LibCall {
            r#fn,
            args,
            r#type,
            loc,
        } if r#fn == "error.new" => {
            let capture = capture_site(loc, function, module);
            let Type::Object { class_name } = r#type else {
                unreachable!("IR validated")
            };
            let index = class_index(class_name);
            let options = args.get(1).map(|options| {
                format!("let options = {}; if native_value_test(&options, \"object\") && native_value_has_own(options.clone(), runtime::string(\"cause\")) {{ let cause = native_value_get(options, runtime::string(\"cause\")); object.with_mut(|object| native_error_define(object.error.as_mut().expect(\"validated Error receiver\"), \"cause\", cause)); }}", expr(options, function, module))
            }).unwrap_or_default();
            format!(
                "{{ let message = {}; let object = instance_allocate_{index}(NativeClass({index})); object.with_mut(|object| object.error.as_mut().expect(\"validated Error receiver\").message = NativeValue::String(message)); {options} {capture} object }}",
                expr(&args[0], function, module),
            )
        }
        Expr::LibCall {
            r#fn, args, r#type, ..
        } if r#fn == "error.domException" => {
            let Type::Object { class_name } = r#type else {
                unreachable!("IR validated")
            };
            let index = class_index(class_name);
            format!(
                "{{ let message = {}; let name = {}; let code = match name.well_formed_utf8().unwrap_or(\"\") {{ \"IndexSizeError\" => 1.0, \"DOMStringSizeError\" => 2.0, \"HierarchyRequestError\" => 3.0, \"WrongDocumentError\" => 4.0, \"InvalidCharacterError\" => 5.0, \"NoDataAllowedError\" => 6.0, \"NoModificationAllowedError\" => 7.0, \"NotFoundError\" => 8.0, \"NotSupportedError\" => 9.0, \"InUseAttributeError\" => 10.0, \"InvalidStateError\" => 11.0, \"SyntaxError\" => 12.0, \"InvalidModificationError\" => 13.0, \"NamespaceError\" => 14.0, \"InvalidAccessError\" => 15.0, \"ValidationError\" => 16.0, \"TypeMismatchError\" => 17.0, \"SecurityError\" => 18.0, \"NetworkError\" => 19.0, \"AbortError\" => 20.0, \"URLMismatchError\" => 21.0, \"QuotaExceededError\" => 22.0, \"TimeoutError\" => 23.0, \"InvalidNodeTypeError\" => 24.0, \"DataCloneError\" => 25.0, _ => 0.0 }}; let object = instance_allocate_{index}(NativeClass({index})); object.with_mut(|object| {{ let error = object.error.as_mut().expect(\"validated DOMException receiver\"); error.message = NativeValue::String(message); error.name = NativeValue::String(name); js_data_set(&mut error.own, runtime::string(\"code\"), NativeValue::Number(code)); }}); object }}",
                expr(&args[0], function, module),
                expr(&args[1], function, module),
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "error.domExceptionCtor" => {
            format!(
                "{{ let object = {}; let message = {}; let name = {}; let code = match name.well_formed_utf8().unwrap_or(\"\") {{ \"IndexSizeError\" => 1.0, \"DOMStringSizeError\" => 2.0, \"HierarchyRequestError\" => 3.0, \"WrongDocumentError\" => 4.0, \"InvalidCharacterError\" => 5.0, \"NoDataAllowedError\" => 6.0, \"NoModificationAllowedError\" => 7.0, \"NotFoundError\" => 8.0, \"NotSupportedError\" => 9.0, \"InUseAttributeError\" => 10.0, \"InvalidStateError\" => 11.0, \"SyntaxError\" => 12.0, \"InvalidModificationError\" => 13.0, \"NamespaceError\" => 14.0, \"InvalidAccessError\" => 15.0, \"ValidationError\" => 16.0, \"TypeMismatchError\" => 17.0, \"SecurityError\" => 18.0, \"NetworkError\" => 19.0, \"AbortError\" => 20.0, \"URLMismatchError\" => 21.0, \"QuotaExceededError\" => 22.0, \"TimeoutError\" => 23.0, \"InvalidNodeTypeError\" => 24.0, \"DataCloneError\" => 25.0, _ => 0.0 }}; object.with_mut(|object| {{ let error = object.error.as_mut().expect(\"validated DOMException receiver\"); error.message = NativeValue::String(message); error.name = NativeValue::String(name); js_data_set(&mut error.own, runtime::string(\"code\"), NativeValue::Number(code)); }}); }}",
                expr(&args[0], function, module),
                expr(&args[1], function, module),
                expr(&args[2], function, module),
            )
        }
        Expr::LibCall {
            r#fn,
            args,
            r#type,
            loc,
            ..
        } if r#fn == "error.suppressed" => {
            let Type::Object { class_name } = r#type else {
                unreachable!("IR validated")
            };
            let index = class_index(class_name);
            let args = args
                .iter()
                .map(|arg| expr(arg, function, module))
                .collect::<Vec<_>>()
                .join(", ");
            let capture = capture_site(loc, function, module);
            format!(
                "{{ let args = [{args}]; let object = instance_allocate_{index}(NativeClass({index})); native_suppressed_error_init(&object, &args); {capture} object }}"
            )
        }
        Expr::LibCall {
            r#fn,
            args,
            r#type,
            loc,
        } if r#fn == "error.aggregate" => {
            let Type::Object { class_name } = r#type else {
                unreachable!("IR validated")
            };
            let index = class_index(class_name);
            let options = args.get(2).map(|options| {
                format!("let options = {}; if native_value_test(&options, \"object\") && native_value_has_own(options.clone(), runtime::string(\"cause\")) {{ let cause = native_value_get(options, runtime::string(\"cause\")); native_error_define(error, \"cause\", cause); }}", expr(options, function, module))
            }).unwrap_or_default();
            format!(
                "{{ let source = {}; let message = {}; let values = native_value_apply_arguments(&source); let errors = NativeValue::Array(runtime::array_new(values)); let object = instance_allocate_{index}(NativeClass({index})); object.with_mut(|object| {{ let error = object.error.as_mut().expect(\"validated AggregateError receiver\"); error.message = NativeValue::String(message); native_error_define(error, \"errors\", errors); {options} }}); object }}",
                expr(&args[0], function, module),
                expr(&args[1], function, module),
            )
        }
        Expr::LibCall {
            r#fn, args, loc, ..
        } if r#fn == "error.ctor" => {
            let capture = capture_site(loc, function, module);
            let options = args.get(2).map(|options| {
                format!("let options = {}; if native_value_test(&options, \"object\") && native_value_has_own(options.clone(), runtime::string(\"cause\")) {{ let cause = native_value_get(options, runtime::string(\"cause\")); object.with_mut(|object| native_error_define(object.error.as_mut().expect(\"validated Error receiver\"), \"cause\", cause)); }}", expr(options, function, module))
            }).unwrap_or_default();
            format!(
                "{{ let object = {}; let message = {}; object.with_mut(|object| object.error.as_mut().expect(\"validated Error receiver\").message = NativeValue::String(message)); {options} {capture} }}",
                expr(&args[0], function, module),
                expr(&args[1], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "error.captureStackTrace" => {
            let boxed =
                |value: &Expr| values::boxed(&value.ty(), &expr(value, function, module), module);
            let constructor = args
                .get(1)
                .map(boxed)
                .unwrap_or_else(|| "NativeValue::Undefined".into());
            format!("native_capture_stack({}, {constructor})", boxed(&args[0]))
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "error.stack" => {
            format!(
                "native_value_get_static({}, \"stack\")",
                expr(&args[0], function, module)
            )
        }
        Expr::LibCall { r#fn, args, .. } if r#fn == "error.toString" => {
            format!("error_string({})", expr(&args[0], function, module))
        }
        _ => return None,
    })
}
