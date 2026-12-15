//! Group bindings by storage type. Each binding retains an independent
//! initialization state, including during recursive module evaluation.
use super::*;
use std::collections::HashMap;
use std::fmt::Write;

pub(super) struct Layout<'a> {
    groups: Vec<(&'a Type, usize)>,
    globals: HashMap<&'a str, (usize, usize)>,
    lazy: HashMap<usize, usize>,
}

impl<'a> Layout<'a> {
    pub(super) fn new(module: &'a Module) -> Self {
        let mut groups = Vec::new();
        let mut globals = HashMap::new();
        let mut ids = HashMap::new();
        for global in &module.globals {
            let group = *ids.entry(&global.r#type).or_insert_with(|| {
                groups.push((&global.r#type, 0));
                groups.len() - 1
            });
            let offset = groups[group].1;
            globals.insert(global.id.as_str(), (group, offset));
            groups[group].1 += 1;
        }
        let lazy = module
            .functions
            .iter()
            .enumerate()
            .filter(|(_, function)| function.name.starts_with("%lazy_module_"))
            .enumerate()
            .map(|(slot, (index, _))| (index, slot))
            .collect();
        Self {
            groups,
            globals,
            lazy,
        }
    }
}

pub(super) fn definitions(module: &Emission<'_>, output: &mut String) {
    let layout = &module.storage;
    if !layout.lazy.is_empty() {
        writeln!(
            output,
            "const NATIVE_MODULE_COUNT: usize = {};",
            layout.lazy.len()
        )
        .unwrap();
        output.push_str(r#"
thread_local! {
    static MODULE_CACHE: Vec<std::cell::RefCell<Option<runtime::Gc<runtime::NativeModuleCache<()>>>>> =
        (0..NATIVE_MODULE_COUNT).map(|_| std::cell::RefCell::new(None)).collect();
    static MODULE_EVAL: Vec<std::cell::RefCell<Option<runtime::JsPromise<()>>>> =
        (0..NATIVE_MODULE_COUNT).map(|_| std::cell::RefCell::new(None)).collect();
}
fn native_module_cache(index: usize) -> runtime::Gc<runtime::NativeModuleCache<()>> {
    MODULE_CACHE.with(|slots| slots[index].borrow_mut().get_or_insert_with(runtime::module_cache_new).clone())
}
fn native_module_evaluate(index: usize, initialize: fn()) {
    let (evaluation, start) = MODULE_EVAL.with(|slots| {
        let mut slot = slots[index].borrow_mut();
        if let Some(value) = &*slot { (value.clone(), false) } else {
            let value = runtime::promise_new();
            *slot = Some(value.clone());
            (value, true)
        }
    });
    if start {
        runtime::module_evaluate_sync(&evaluation, initialize);
    } else {
        runtime::module_cached_sync(&evaluation);
    }
}
"#);
        for (index, function) in module.functions.iter().enumerate() {
            if let Some(slot) = layout.lazy.get(&index) {
                let initializer = super::function_name(&function.name);
                writeln!(output, "fn native_module_eval_{index}() {{ native_module_evaluate({slot}, {initializer}); }}").unwrap();
            }
        }
    }
    if !layout.groups.is_empty() {
        output.push_str(r#"
type NativeBindingSlots<T> = std::thread::LocalKey<Vec<std::cell::RefCell<Option<T>>>>;
fn native_global_read<T: Clone>(slots: &'static NativeBindingSlots<T>, index: usize, message: &'static str) -> T {
    slots.with(|slots| slots[index].borrow().as_ref().cloned())
        .unwrap_or_else(|| runtime::throw_reference_error(message.into()))
}
fn native_global_write<T>(slots: &'static NativeBindingSlots<T>, index: usize, value: T, check: Option<&'static str>) {
    slots.with(|slots| {
        let mut slot = slots[index].borrow_mut();
        if let Some(message) = check {
            if slot.is_none() { runtime::throw_reference_error(message.into()); }
        } else {
            assert!(slot.is_none(), "js-rust: repeated module initialization");
        }
        *slot = Some(value);
    });
}
fn native_global_clear<T>(slots: &'static NativeBindingSlots<T>, index: usize) {
    slots.with(|slots| { slots[index].borrow_mut().take(); });
}
"#);
        for (group, (ty, count)) in layout.groups.iter().enumerate() {
            let ty = rust_type((*ty).clone(), module);
            writeln!(output, "thread_local! {{ static GLOBAL_{group}: Vec<std::cell::RefCell<Option<{ty}>>> = (0..{count}).map(|_| std::cell::RefCell::new(None)).collect(); }}").unwrap();
        }
    }
    output.push_str("fn clear_module_storage() {\n");
    if module.cached_namespaces {
        output.push_str("NATIVE_MODULE_NAMESPACES.with(|slots| slots.borrow_mut().clear());\n");
    }
    // These objects keep the Buffer exports and their property descriptors
    // alive for identity checks. Release both roots before the heap audit.
    if module.buffer_objects {
        output.push_str("NATIVE_BUFFER_MODULE.with(|slot| slot.borrow_mut().take());\n");
        output.push_str("NATIVE_BUFFER_CONSTRUCTOR.with(|slot| slot.borrow_mut().take());\n");
    }
    if !layout.lazy.is_empty() {
        output.push_str("for i in 0..NATIVE_MODULE_COUNT { MODULE_CACHE.with(|slots| { slots[i].borrow_mut().take(); }); MODULE_EVAL.with(|slots| { slots[i].borrow_mut().take(); }); }\n");
    }
    if !module.classes.is_empty() {
        output.push_str("clear_class_storage();\n");
        output.push_str("CLASS_STATIC_SYMBOLS.with(|slots| slots.borrow_mut().clear());\n");
    }
    for global in module.globals.iter().rev() {
        let (group, index) = layout.globals[global.id.as_str()];
        writeln!(output, "native_global_clear(&GLOBAL_{group}, {index});").unwrap();
    }
    output.push_str("}\n");
}

pub(super) fn cache(module: &Emission<'_>, index: usize) -> String {
    format!("native_module_cache({})", module.storage.lazy[&index])
}

pub(super) fn read(module: &Emission<'_>, global: &crate::ir::Global) -> String {
    let (group, index) = module.storage.globals[global.id.as_str()];
    let message = format!("Cannot access '{}' before initialization", global.name);
    format!("native_global_read(&GLOBAL_{group}, {index}, {message:?})")
}

pub(super) fn set_expression(
    module: &Emission<'_>,
    global: &crate::ir::Global,
    value: &str,
) -> String {
    let (group, index) = module.storage.globals[global.id.as_str()];
    let message = format!("Cannot access '{}' before initialization", global.name);
    format!("native_global_write(&GLOBAL_{group}, {index}, {value}, Some({message:?}))")
}

pub(super) fn write(
    module: &Emission<'_>,
    function: &Function,
    stmt: &Stmt,
    global: &crate::ir::Global,
    value: String,
) -> String {
    if module.initializes(stmt, function, &global.id) {
        let (group, index) = module.storage.globals[global.id.as_str()];
        format!("native_global_write(&GLOBAL_{group}, {index}, {value}, None);\n")
    } else {
        format!("{};\n", set_expression(module, global, &value))
    }
}
