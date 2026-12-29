// The `WebAssembly` namespace over the runtime's wasm interpreter. Exported
// functions convert JavaScript arguments and results as V8 does (i32/f32/f64
// are Numbers, i64 is BigInt); imported functions call back into JavaScript.
// `memory.buffer` aliases the instance's linear memory. Standalone Memory,
// Table and Global constructors and instantiateStreaming throw JSR1031.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeTableOp { Get, Set, Grow }

#[derive(Clone)]
enum NativeWasm {
    Static(u8),
    Function(runtime::JsWasmInstance, u32),
    Memory(runtime::JsWasmInstance),
    MemoryGrow(runtime::JsWasmInstance),
    Table(runtime::JsWasmInstance, u32),
    TableMethod(runtime::JsWasmInstance, u32, NativeTableOp),
    Global(runtime::JsWasmInstance, u32),
    Module(std::rc::Rc<runtime::WasmModule>),
}

impl NativeTrace for NativeWasm {
    fn trace_native(&self, tracer: &mut runtime::Tracer<'_>) {
        match self {
            NativeWasm::Function(instance, _)
            | NativeWasm::Memory(instance)
            | NativeWasm::MemoryGrow(instance)
            | NativeWasm::Table(instance, _)
            | NativeWasm::TableMethod(instance, ..)
            | NativeWasm::Global(instance, _) => tracer.edge(instance),
            NativeWasm::Static(_) | NativeWasm::Module(_) => {}
        }
    }
}

const NATIVE_WASM_STATICS: [&str; 12] = [
    "instantiate",
    "instantiateStreaming",
    "validate",
    "compile",
    "RuntimeError",
    "CompileError",
    "LinkError",
    "Module",
    "Instance",
    "Memory",
    "Table",
    "Global",
];

thread_local! {
    static NATIVE_WEBASSEMBLY: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}

fn native_webassembly_value() -> NativeValue {
    NATIVE_WEBASSEMBLY.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let object = NativeValue::Object(runtime::Gc::new(NativeMap {
                    null_prototype: false,
                    symbol_properties: None,
                    entries: Vec::new(),
                    hash_index: NativeHashIndex::default(),
                }));
                // V8's namespace members are non-enumerable.
                for (index, name) in NATIVE_WASM_STATICS.iter().enumerate() {
                    native_define_ordinary_data_descriptor(&object, &runtime::string(name), runtime::DataDescriptor {
                        value: Some(NativeValue::Wasm(NativeWasm::Static(index as u8))),
                        writable: Some(true),
                        enumerable: Some(false),
                        configurable: Some(true),
                    });
                }
                object
            })
            .clone()
    })
}

fn native_wasm_is_function(wasm: &NativeWasm) -> bool {
    matches!(
        wasm,
        NativeWasm::Static(_) | NativeWasm::Function(..) | NativeWasm::MemoryGrow(_) | NativeWasm::TableMethod(..)
    )
}

fn native_wasm_same(left: &NativeWasm, right: &NativeWasm) -> bool {
    match (left, right) {
        (NativeWasm::Static(a), NativeWasm::Static(b)) => a == b,
        (NativeWasm::Function(a, i), NativeWasm::Function(b, j)) => a.ptr_eq(b) && i == j,
        (NativeWasm::Memory(a), NativeWasm::Memory(b))
        | (NativeWasm::MemoryGrow(a), NativeWasm::MemoryGrow(b)) => a.ptr_eq(b),
        (NativeWasm::Table(a, i), NativeWasm::Table(b, j)) => a.ptr_eq(b) && i == j,
        (NativeWasm::TableMethod(a, i, x), NativeWasm::TableMethod(b, j, y)) => a.ptr_eq(b) && i == j && x == y,
        (NativeWasm::Global(a, i), NativeWasm::Global(b, j)) => a.ptr_eq(b) && i == j,
        (NativeWasm::Module(a), NativeWasm::Module(b)) => std::rc::Rc::ptr_eq(a, b),
        _ => false,
    }
}

fn native_wasm_link_error(message: String) -> ! {
    runtime::throw_value(native_caught(runtime::caught_value(runtime::error_new(
        "LinkError",
        runtime::JsString::from(message),
    ))))
}

fn native_wasm_unported(what: &str) -> ! {
    runtime::throw_error_code(format!("js-rust: WebAssembly.{what} is not ported"), "JSR1031")
}

fn native_wasm_to_value(value: runtime::WasmValue) -> NativeValue {
    match value {
        runtime::WasmValue::I32(value) => NativeValue::Number(f64::from(value)),
        runtime::WasmValue::I64(value) => NativeValue::BigInt(runtime::bigint_from_i64(value)),
        runtime::WasmValue::F32(value) => NativeValue::Number(f64::from(value)),
        runtime::WasmValue::F64(value) => NativeValue::Number(value),
        runtime::WasmValue::ExternRef(None) => NativeValue::Null,
        runtime::WasmValue::ExternRef(Some(value)) => value.get::<NativeValue>()
            .expect("js-rust: wasm host reference ABI").clone(),
        runtime::WasmValue::FuncRef(_) => native_wasm_unported("function reference outside its instance"),
    }
}

fn native_wasm_from_value(value: &NativeValue, ty: runtime::WasmType) -> runtime::WasmValue {
    match ty {
        runtime::WasmType::ExternRef => runtime::WasmValue::ExternRef(
            (!matches!(value, NativeValue::Null)).then(|| runtime::WasmExternRef::new(value.clone()))
        ),
        runtime::WasmType::I32 => runtime::WasmValue::I32(runtime::to_int32(native_compare_number(value))),
        runtime::WasmType::F32 => runtime::WasmValue::F32(native_compare_number(value) as f32),
        runtime::WasmType::F64 => runtime::WasmValue::F64(native_compare_number(value)),
        runtime::WasmType::I64 => match value {
            NativeValue::BigInt(big) => {
                let wrapped = runtime::bigint_as_int_n(64.0, big);
                runtime::WasmValue::I64(runtime::bigint_to_i64(&wrapped).unwrap_or(0))
            }
            other => runtime::throw_type_error(format!("Cannot convert {} to a BigInt", native_value_inspect(other.clone()))),
        },
    }
}

fn native_wasm_bytes(source: &NativeValue, operation: &str) -> Vec<u8> {
    if let NativeValue::ArrayBuffer(bytes) = source {
        return runtime::bytes_u8_values(&runtime::bytes_u8_window_view(bytes));
    }
    match native_value_bytes(source) {
        Some(bytes) => runtime::bytes_u8_values(&bytes),
        None => runtime::throw_type_error(format!(
            "WebAssembly.{operation}(): Argument 0 must be a buffer source"
        )),
    }
}

fn native_wasm_function_value(instance: &runtime::JsWasmInstance, index: u32) -> NativeValue {
    NativeValue::Wasm(NativeWasm::Function(instance.clone(), index))
}

fn native_wasm_exports(instance: &runtime::JsWasmInstance) -> NativeValue {
    let mut entries = Vec::new();
    for export in runtime::wasm_instance_exports(instance) {
        let value = match export.kind {
            0 => native_wasm_function_value(instance, export.index),
            1 => NativeValue::Wasm(NativeWasm::Table(instance.clone(), export.index)),
            2 => NativeValue::Wasm(NativeWasm::Memory(instance.clone())),
            _ => NativeValue::Wasm(NativeWasm::Global(instance.clone(), export.index)),
        };
        entries.push((runtime::string(&export.name), value));
    }
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: true,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }))
}

/// Link `imports` against the module and instantiate it: imported functions
/// become host closures calling the JavaScript function values.
fn native_wasm_instantiate(module: &std::rc::Rc<runtime::WasmModule>, imports: &NativeValue, operation: &str) -> runtime::JsWasmInstance {
    let declared = runtime::wasm_module_imports(module);
    if !declared.is_empty() && matches!(imports, NativeValue::Undefined | NativeValue::Null) {
        runtime::throw_type_error(format!("WebAssembly.{operation}(): Imports argument must be present and must be an object"));
    }
    let callbacks = std::rc::Rc::new(std::cell::RefCell::new(Vec::<NativeValue>::new()));
    let mut hosts: Vec<runtime::WasmHostFn> = Vec::new();
    let mut globals = Vec::new();
    for (position, import) in declared.iter().enumerate() {
        let namespace = native_value_get(imports.clone(), runtime::string(&import.module));
        if !(native_value_test(&namespace, "object") || native_value_is_function(&namespace)) {
            runtime::throw_type_error(format!(
                "WebAssembly.{operation}(): Import #{position} \"{}\": module is not an object or function",
                import.module
            ));
        }
        let value = native_value_get(namespace, runtime::string(&import.name));
        match import.kind {
            runtime::WasmImportKind::Func(_) => {
                if !native_value_is_function(&value) {
                    native_wasm_link_error(format!(
                        "WebAssembly.{operation}(): Import #{position} \"{}\" \"{}\": function import requires a callable",
                        import.module, import.name
                    ));
                }
                let slot = callbacks.borrow().len();
                callbacks.borrow_mut().push(value);
                let held = std::rc::Rc::downgrade(&callbacks);
                hosts.push(std::rc::Rc::new(move |args: &[runtime::WasmValue], results: &[runtime::WasmType]| {
                    let callee = held
                        .upgrade()
                        .and_then(|callbacks| callbacks.borrow().get(slot).cloned())
                        .unwrap_or(NativeValue::Undefined);
                    let args = args.iter().map(|value| native_wasm_to_value(value.clone())).collect();
                    let result = native_value_call(callee, args, "WebAssembly import");
                    match results {
                        [] => Vec::new(),
                        [ty] => vec![native_wasm_from_value(&result, *ty)],
                        types => {
                            let values = match &result {
                                NativeValue::Array(array) => runtime::array_values(array),
                                _ => runtime::throw_type_error("multi-return value must be iterable".into()),
                            };
                            types
                                .iter()
                                .enumerate()
                                .map(|(index, ty)| native_wasm_from_value(values.get(index).unwrap_or(&NativeValue::Undefined), *ty))
                                .collect()
                        }
                    }
                }));
            }
            runtime::WasmImportKind::Global(ty, _) => {
                if matches!(ty, runtime::WasmType::I64) && !matches!(value, NativeValue::BigInt(_)) {
                    native_wasm_link_error(format!(
                        "WebAssembly.{operation}(): Import #{position} \"{}\" \"{}\": global import must be a BigInt",
                        import.module, import.name
                    ));
                }
                if !matches!(ty, runtime::WasmType::I64 | runtime::WasmType::ExternRef) && !matches!(value, NativeValue::Number(_)) {
                    native_wasm_link_error(format!(
                        "WebAssembly.{operation}(): Import #{position} \"{}\" \"{}\": global import must be a number",
                        import.module, import.name
                    ));
                }
                globals.push(native_wasm_from_value(&value, ty));
            }
            _ => native_wasm_unported("instantiate with an imported memory or table"),
        }
    }
    // The instance owns the callback table through its trace closure; the
    // host closures only hold it weakly, so no reference cycle outlives it.
    let trace: runtime::WasmTrace = std::rc::Rc::new(move |tracer| {
        for callback in callbacks.borrow().iter() {
            callback.trace_native(tracer);
        }
    });
    runtime::wasm_instantiate(module, hosts, globals, Some(trace))
}

fn native_wasm_instance_object(instance: &runtime::JsWasmInstance) -> NativeValue {
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: vec![(runtime::string("exports"), native_wasm_exports(instance))],
        hash_index: NativeHashIndex::default(),
    }))
}

/// Run `body`; a JavaScript throw becomes a rejected promise.
fn native_wasm_promise(body: impl FnOnce() -> NativeValue) -> NativeValue {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => NativeValue::Promise(native_promise_resolved(value)),
        Err(payload) => NativeValue::Promise(runtime::promise_rejected(runtime::caught_from_panic(payload))),
    }
}

fn native_wasm_error(name: &str, args: &[NativeValue]) -> NativeValue {
    let message = match args.first() {
        None | Some(NativeValue::Undefined) => runtime::string(""),
        Some(value) => native_value_string(value.clone()),
    };
    native_caught(runtime::caught_value(runtime::error_new(name, message)))
}

fn native_wasm_static_call(index: u8, args: Vec<NativeValue>) -> NativeValue {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(NativeValue::Undefined);
    match index {
        0 => {
            let source = arg(0);
            let imports = arg(1);
            if let NativeValue::Wasm(NativeWasm::Module(module)) = &source {
                let module = module.clone();
                return native_wasm_promise(move || {
                    native_wasm_instance_object(&native_wasm_instantiate(&module, &imports, "instantiate"))
                });
            }
            native_wasm_promise(move || {
                let module = runtime::wasm_compile(&native_wasm_bytes(&source, "instantiate"));
                let instance = native_wasm_instantiate(&module, &imports, "instantiate");
                NativeValue::Object(runtime::Gc::new(NativeMap {
                    null_prototype: false,
                    symbol_properties: None,
                    entries: vec![
                        (runtime::string("instance"), native_wasm_instance_object(&instance)),
                        (runtime::string("module"), NativeValue::Wasm(NativeWasm::Module(module))),
                    ],
                    hash_index: NativeHashIndex::default(),
                }))
            })
        }
        1 => native_wasm_unported("instantiateStreaming"),
        2 => {
            let bytes = native_wasm_bytes(&arg(0), "validate");
            let valid = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                runtime::wasm_compile(&bytes);
            }));
            match valid {
                Ok(()) => NativeValue::Boolean(true),
                Err(payload) => {
                    let _ = runtime::caught_from_panic(payload);
                    NativeValue::Boolean(false)
                }
            }
        }
        3 => {
            let source = arg(0);
            native_wasm_promise(move || {
                NativeValue::Wasm(NativeWasm::Module(runtime::wasm_compile(&native_wasm_bytes(&source, "compile"))))
            })
        }
        4..=8 => runtime::throw_type_error(format!(
            "Class constructor {} cannot be invoked without 'new'",
            NATIVE_WASM_STATICS[index as usize]
        )),
        other => native_wasm_unported(NATIVE_WASM_STATICS[other as usize]),
    }
}

fn native_wasm_construct(index: u8, args: Vec<NativeValue>) -> NativeValue {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(NativeValue::Undefined);
    match index {
        4 => native_wasm_error("RuntimeError", &args),
        5 => native_wasm_error("CompileError", &args),
        6 => native_wasm_error("LinkError", &args),
        7 => NativeValue::Wasm(NativeWasm::Module(runtime::wasm_compile(&native_wasm_bytes(&arg(0), "Module")))),
        8 => {
            let NativeValue::Wasm(NativeWasm::Module(module)) = arg(0) else {
                runtime::throw_type_error("WebAssembly.Instance(): Argument 0 must be a WebAssembly.Module".into());
            };
            native_wasm_instance_object(&native_wasm_instantiate(&module, &arg(1), "Instance"))
        }
        0..=3 => runtime::throw_type_error(format!("WebAssembly.{} is not a constructor", NATIVE_WASM_STATICS[index as usize])),
        other => native_wasm_unported(&format!("{} constructor", NATIVE_WASM_STATICS[other as usize])),
    }
}

/// `error instanceof WebAssembly.RuntimeError` (and CompileError/LinkError).
fn native_wasm_instanceof(value: &NativeValue, index: u8) -> bool {
    let name = match index {
        4 => "RuntimeError",
        5 => "CompileError",
        6 => "LinkError",
        _ => return false,
    };
    native_value_test(value, "object")
        && matches!(native_value_get(value.clone(), runtime::string("name")), NativeValue::String(found) if found == name)
}

fn native_wasm_call(wasm: NativeWasm, args: Vec<NativeValue>) -> NativeValue {
    match wasm {
        NativeWasm::Static(index) => native_wasm_static_call(index, args),
        NativeWasm::Function(instance, index) => {
            let ty = runtime::wasm_function_type(&instance, index as usize);
            let wasm_args = ty
                .params
                .iter()
                .enumerate()
                .map(|(position, ty)| native_wasm_from_value(args.get(position).unwrap_or(&NativeValue::Undefined), *ty))
                .collect();
            let results = runtime::wasm_call(&instance, index as usize, wasm_args);
            match results.as_slice() {
                [] => NativeValue::Undefined,
                [value] => native_wasm_to_value(value.clone()),
                values => NativeValue::Array(runtime::array_new(values.iter().map(|value| native_wasm_to_value(value.clone())).collect())),
            }
        }
        NativeWasm::MemoryGrow(instance) => {
            let delta = native_compare_number(args.first().unwrap_or(&NativeValue::Undefined));
            if !(0.0..=4294967295.0).contains(&delta) {
                runtime::throw_type_error("WebAssembly.Memory.grow(): Argument 0 must be convertible to a valid number".into());
            }
            match runtime::wasm_memory_grow(&instance, delta as u32) {
                Some(previous) => NativeValue::Number(f64::from(previous)),
                None => runtime::throw_range_error("WebAssembly.Memory.grow(): Maximum memory size exceeded".into()),
            }
        }
        NativeWasm::TableMethod(instance, table, op) => {
            let name = match op {
                NativeTableOp::Get => "get",
                NativeTableOp::Set => "set",
                NativeTableOp::Grow => "grow",
            };
            let raw = native_compare_number(args.first().unwrap_or(&NativeValue::Undefined));
            if !raw.is_finite() || !(0.0..=4294967295.0).contains(&raw.trunc()) {
                runtime::throw_type_error(format!("WebAssembly.Table.{name}(): Argument 0 must be convertible to a valid number"));
            }
            let index = raw as u32;
            let external = runtime::wasm_table_is_external(&instance, table);
            let invalid = || -> ! {
                let kind = if external { "externref" } else { "funcref" };
                runtime::throw_range_error(format!(
                    "WebAssembly.Table.{name}(): invalid address {index} in {kind} table of size {}",
                    runtime::wasm_table_size(&instance, table)
                ))
            };
            if op == NativeTableOp::Get {
                return match runtime::wasm_table_read(&instance, table, index as usize) {
                    Some(runtime::WasmValue::FuncRef(Some(function))) => native_wasm_function_value(&instance, function),
                    Some(runtime::WasmValue::FuncRef(None)) => NativeValue::Null,
                    Some(value) => native_wasm_to_value(value),
                    None => invalid(),
                };
            }
            if op == NativeTableOp::Set && index as usize >= runtime::wasm_table_size(&instance, table) {
                invalid();
            }
            let value = if external {
                native_wasm_from_value(args.get(1).unwrap_or(&NativeValue::Undefined), runtime::WasmType::ExternRef)
            } else {
                match args.get(1) {
                    None | Some(NativeValue::Null) => runtime::WasmValue::FuncRef(None),
                    Some(NativeValue::Wasm(NativeWasm::Function(owner, function))) if instance.ptr_eq(owner) =>
                        runtime::WasmValue::FuncRef(Some(*function)),
                    Some(NativeValue::Wasm(NativeWasm::Function(..))) => native_wasm_unported("cross-instance function references"),
                    _ => runtime::throw_type_error(format!("WebAssembly.Table.{name}(): invalid funcref value")),
                }
            };
            if op == NativeTableOp::Grow {
                return match runtime::wasm_table_grow(&instance, table, index, value) {
                    Some(previous) => NativeValue::Number(previous as f64),
                    None => runtime::throw_range_error(format!("WebAssembly.Table.grow(): failed to grow table by {index}")),
                };
            }
            if !runtime::wasm_table_write(&instance, table, index as usize, value) { invalid(); }
            NativeValue::Undefined
        }
        NativeWasm::Memory(_) | NativeWasm::Table(..) | NativeWasm::Global(..) | NativeWasm::Module(_) => {
            runtime::throw_type_error("value is not a function".into())
        }
    }
}

fn native_wasm_get(wasm: &NativeWasm, key: &runtime::JsString) -> NativeValue {
    match (wasm, key.well_formed_utf8().unwrap_or("")) {
        (NativeWasm::Static(index), "name") => NativeValue::String(runtime::string(NATIVE_WASM_STATICS[*index as usize])),
        (NativeWasm::Function(instance, index), "length") => {
            NativeValue::Number(runtime::wasm_function_type(instance, *index as usize).params.len() as f64)
        }
        (NativeWasm::Function(_, index), "name") => NativeValue::String(runtime::string(&index.to_string())),
        (NativeWasm::Memory(instance), "buffer") => NativeValue::ArrayBuffer(runtime::wasm_memory_buffer(instance)),
        (NativeWasm::Memory(instance), "grow") => NativeValue::Wasm(NativeWasm::MemoryGrow(instance.clone())),
        (NativeWasm::Table(instance, table), "length") => NativeValue::Number(runtime::wasm_table_size(instance, *table) as f64),
        (NativeWasm::Table(instance, table), name @ ("get" | "set" | "grow")) => {
            let op = match name {
                "get" => NativeTableOp::Get,
                "set" => NativeTableOp::Set,
                _ => NativeTableOp::Grow,
            };
            NativeValue::Wasm(NativeWasm::TableMethod(instance.clone(), *table, op))
        }
        (NativeWasm::Global(instance, index), "value") => native_wasm_to_value(runtime::wasm_global_get(instance, *index as usize)),
        (_, "then") => NativeValue::Undefined,
        (NativeWasm::Memory(_) | NativeWasm::Table(..) | NativeWasm::Global(..) | NativeWasm::Module(_), _) => {
            NativeValue::Undefined
        }
        _ => NativeValue::Undefined,
    }
}

fn native_wasm_set(wasm: &NativeWasm, key: &runtime::JsString, value: &NativeValue) -> bool {
    match wasm {
        NativeWasm::Global(instance, index) if key == "value" => {
            let (ty, mutable) = runtime::wasm_global_type(instance, *index as usize);
            if !mutable {
                runtime::throw_type_error("WebAssembly.Global.value: Can't set the value of an immutable global.".into());
            }
            runtime::wasm_global_set(instance, *index as usize, native_wasm_from_value(value, ty));
            true
        }
        _ => false,
    }
}
