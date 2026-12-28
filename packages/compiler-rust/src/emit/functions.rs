//! Typed function identities and lexical cells participate in cycle collection.
use super::*;
use std::fmt::Write;

pub(super) fn signature(function: &Function) -> Type {
    Type::Func {
        rest: function.rest,
        params: function.params.iter().map(|p| p.r#type.clone()).collect(),
        ret: Box::new(function.call_result()),
    }
}
pub(super) fn reads_receiver(ty: &Type, module: &Emission<'_>) -> bool {
    module.function_reads_receiver(ty)
}
pub(super) fn collect_types(
    module: &Module,
    callable_functions: &std::collections::HashSet<String>,
) -> Vec<Type> {
    fn visit(ty: &Type, found: &mut Vec<Type>) {
        match ty {
            Type::Func { params, ret, .. } => {
                if found.contains(ty) {
                    return;
                }
                found.push(ty.clone());
                for param in params {
                    visit(param, found);
                }
                visit(ret, found);
            }
            Type::Array { elem } | Type::Set { elem } => visit(elem, found),
            Type::Promise { inner } => visit(inner, found),
            Type::Generator {
                yield_type,
                return_type,
                next_type,
                ..
            } => {
                visit(yield_type, found);
                visit(return_type, found);
                visit(next_type, found);
            }
            Type::Map { key, value } => {
                visit(key, found);
                visit(value, found);
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for function in &module.functions {
        if callable_functions.contains(&function.name) {
            visit(&signature(function), &mut found);
        }
        for local in &function.locals {
            visit(&local.r#type, &mut found);
        }
    }
    for record in &module.records {
        for field in &record.fields {
            visit(&field.r#type, &mut found);
        }
        if let Some(value) = &record.index_value {
            visit(value, &mut found);
        }
    }
    for union in &module.unions {
        for arm in &union.arms {
            visit(arm, &mut found);
        }
    }
    for global in &module.globals {
        visit(&global.r#type, &mut found);
    }
    module.visit_expressions(&mut |e| visit(&e.ty(), &mut found));
    found
}
pub(super) fn type_name(ty: &Type, module: &Emission<'_>) -> String {
    format!("NativeFunction{}", module.function_type_id(ty))
}
/// How values of one signature are stored. Signatures share the storage types,
/// so a program with thousands of closures still has three of them.
#[derive(Clone, Copy, PartialEq)]
enum Storage {
    /// No compiled function has this signature; values forward to another one.
    Forward,
    /// Compiled functions without captures.
    Static,
    /// At least one compiled function captures variables.
    Closure,
}

impl Storage {
    fn of(targets: &[(usize, &Function)]) -> Self {
        if targets.is_empty() {
            Self::Forward
        } else if targets
            .iter()
            .all(|(_, function)| function.captures.is_none())
        {
            Self::Static
        } else {
            Self::Closure
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Static => "static",
            Self::Closure => "closure",
        }
    }

    fn type_name(self) -> &'static str {
        match self {
            Self::Forward => "NativeFunctionForward",
            Self::Static => "NativeFunctionStatic",
            Self::Closure => "NativeFunctionClosure",
        }
    }
}

/// The compiled functions a value of each signature can call.
fn targets_by_type<'a>(
    module: &'a Emission<'_>,
) -> std::collections::HashMap<Type, Vec<(usize, &'a Function)>> {
    let mut targets = std::collections::HashMap::<Type, Vec<(usize, &Function)>>::new();
    for (index, function) in module.functions.iter().enumerate() {
        if module.callable_function(&function.name) {
            targets
                .entry(signature(function))
                .or_default()
                .push((index, function));
        }
    }
    targets
}

/// The Rust types of captured variables, in order of first use.
pub(super) fn capture_types(module: &Emission<'_>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    module
        .functions
        .iter()
        .filter(|function| module.callable_function(&function.name))
        .flat_map(|function| function.captures.iter().flatten())
        .map(|capture| rust_type(capture.r#type.clone(), module))
        .filter(|ty| seen.insert(ty.clone()))
        .collect()
}

/// `function_index_<type>`: the IR function index behind a function value of
/// each native function type (static targets and capturing closures), used to
/// answer `fn.name`. Forwarded host functions have no source function.
pub(super) fn index_definitions(module: &Emission<'_>, output: &mut String) {
    // These signatures already share their storage type. Share the
    // accessors too, leaving just a name alias at each typed use site.
    output.push_str(r#"
fn function_original_forward(function: &runtime::Gc<NativeFunctionForward>) -> Option<NativeValue> {
    function.with(|target| match target { NativeFunctionForward::Forward { original, .. } => original.clone() })
}
fn function_index_forward(_: &runtime::Gc<NativeFunctionForward>) -> Option<usize> { None }
fn function_original_static(function: &runtime::Gc<NativeFunctionStatic>) -> Option<NativeValue> {
    function.with(|target| match target { NativeFunctionStatic::Forward { original, .. } => original.clone(), _ => None })
}
fn function_index_static(function: &runtime::Gc<NativeFunctionStatic>) -> Option<usize> {
    function.with(|target| match target { NativeFunctionStatic::Target { target, .. } => Some(*target), _ => None })
}
fn function_original_closure(function: &runtime::Gc<NativeFunctionClosure>) -> Option<NativeValue> {
    function.with(|target| match target { NativeFunctionClosure::Forward { original, .. } => original.clone(), _ => None })
}
fn function_index_closure(function: &runtime::Gc<NativeFunctionClosure>) -> Option<usize> {
    function.with(|target| match target { NativeFunctionClosure::Target { target, .. } => Some(*target), _ => None })
}
"#);
    let targets = targets_by_type(module);
    for ty in module.function_types() {
        let name = type_name(ty, module);
        // A forwarding wrapper (a value coerced into this function type)
        // answers with the original function value.
        let kind = Storage::of(targets.get(ty).map_or(&[], Vec::as_slice)).name();
        writeln!(
            output,
            "use self::function_original_{kind} as function_original_{name};"
        )
        .unwrap();
        writeln!(
            output,
            "use self::function_index_{kind} as function_index_{name};"
        )
        .unwrap();
    }
    super::function_table::definitions(module, output);
}

/// Calls one compiled function from a value of its signature.
fn target_arm(index: usize, function: &Function, params: &[Type], module: &Emission<'_>) -> String {
    let captures = function
        .captures
        .iter()
        .flatten()
        .enumerate()
        .map(|(i, capture)| {
            let id = module.capture_id(&rust_type(capture.r#type.clone(), module));
            format!("native_capture_{id}(captures, {i})")
        });
    let args = function
        .reads_receiver()
        .then(|| "receiver".to_string())
        .into_iter()
        .chain(captures)
        .chain(params.iter().enumerate().map(|(i, ty)| {
            if classes::lazy_constructor_capture(function, &function.params[i].local_id, module) {
                format!(
                    "NativeClassCapture::Value({})",
                    values::box_value(ty, &format!("p{i}"), module)
                )
            } else {
                format!("p{i}")
            }
        }))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{index} => {}({args}),\n", function_name(&function.name))
}

/// Calls the function value a wrapper was made from.
fn forward_call(params: &[Type], ret: &Type, rest: bool, module: &Emission<'_>) -> String {
    let boxed_args = params
        .iter()
        .enumerate()
        .take(params.len().saturating_sub(usize::from(rest)))
        .map(|(i, ty)| values::box_value(ty, &format!("p{i}"), module))
        .collect::<Vec<_>>()
        .join(", ");
    let extend = if rest {
        let index = params.len() - 1;
        let Type::Array { elem } = &params[index] else {
            unreachable!("validated rest ABI")
        };
        let boxed = values::box_value(elem, "item", module);
        format!(
            "args.extend((0..runtime::array_len(&p{index}) as usize).map(|index| {{ let item = runtime::array_get(&p{index}, index as f64); {boxed} }}));"
        )
    } else {
        String::new()
    };
    let call = format!(
        "{{ let mut args = vec![{boxed_args}]; {extend} native_value_call_with_this(original.expect(\"js-rust: cleared function adapter\"), receiver, args, \"function adapter\") }}"
    );
    if *ret == Type::Void {
        format!("{{ {call}; }}")
    } else {
        values::checked_owned(ret, &call, module)
    }
}

pub(super) fn definitions(module: &Emission<'_>, output: &mut String) {
    output.push_str(r#"
#[derive(Clone)]
enum NativeFunctionForward { Forward { original: Option<NativeValue>, properties: Option<runtime::Gc<NativeRecordData>> } }
impl runtime::Trace for NativeFunctionForward { fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
    let Self::Forward { original, properties } = self;
    if let Some(value) = original { value.trace_native(tracer); }
    if let Some(edge) = properties { tracer.edge(edge); }
} }
impl runtime::ClearEdges for NativeFunctionForward { fn clear_edges(&mut self) {
    let Self::Forward { original, properties } = self;
    *original = None; *properties = None;
} }
#[derive(Clone)]
enum NativeFunctionStatic { Forward { original: Option<NativeValue>, properties: Option<runtime::Gc<NativeRecordData>> }, Target { target: usize, properties: Option<runtime::Gc<NativeRecordData>> } }
impl runtime::Trace for NativeFunctionStatic { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { match self {
    Self::Forward { original, properties } => { if let Some(value) = original { value.trace_native(tracer); } if let Some(edge) = properties { tracer.edge(edge); } },
    Self::Target { properties, .. } => { if let Some(edge) = properties { tracer.edge(edge); } }
} } }
impl runtime::ClearEdges for NativeFunctionStatic { fn clear_edges(&mut self) { match self {
    Self::Forward { original, properties } => { *original = None; *properties = None; },
    Self::Target { properties, .. } => { *properties = None; }
} } }
#[derive(Clone)]
enum NativeFunctionClosure { Forward { original: Option<NativeValue>, properties: Option<runtime::Gc<NativeRecordData>> }, Target { target: usize, captures: Option<std::rc::Rc<[NativeCapture]>>, properties: Option<runtime::Gc<NativeRecordData>> } }
impl runtime::Trace for NativeFunctionClosure { fn trace(&self, tracer: &mut runtime::Tracer<'_>) { match self {
    Self::Forward { original, properties } => { if let Some(value) = original { value.trace_native(tracer); } if let Some(edge) = properties { tracer.edge(edge); } },
    Self::Target { captures, properties, .. } => { for capture in captures.iter().flat_map(|captures| captures.iter()) { capture.trace_capture(tracer); } if let Some(edge) = properties { tracer.edge(edge); } }
} } }
impl runtime::ClearEdges for NativeFunctionClosure { fn clear_edges(&mut self) { match self {
    Self::Forward { original, properties } => { *original = None; *properties = None; },
    Self::Target { captures, properties, .. } => { *captures = None; *properties = None; }
} } }
fn native_closure_new(target: usize, captures: std::rc::Rc<[NativeCapture]>) -> runtime::Gc<NativeFunctionClosure> {
    runtime::Gc::new(NativeFunctionClosure::Target { target, captures: Some(captures), properties: Some(native_function_properties_new()) })
}
fn native_object_new() -> NativeValue { NativeValue::Object(native_function_properties_new()) }
#[cold]
fn native_narrowed_tag() -> ! { panic!("invalid narrowed union tag") }
fn native_function_properties_new() -> runtime::Gc<NativeRecordData> {
    runtime::Gc::new(NativeMap { null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() })
}
fn properties_forward(function: &runtime::Gc<NativeFunctionForward>) -> runtime::Gc<NativeRecordData> {
    function.with(|target| match target {
        NativeFunctionForward::Forward { properties, .. } => properties.as_ref().expect("js-rust: cleared function properties").clone(),
    })
}
fn properties_static(function: &runtime::Gc<NativeFunctionStatic>) -> runtime::Gc<NativeRecordData> {
    function.with(|target| match target {
        NativeFunctionStatic::Forward { properties, .. } | NativeFunctionStatic::Target { properties, .. } =>
            properties.as_ref().expect("js-rust: cleared function properties").clone(),
    })
}
fn properties_closure(function: &runtime::Gc<NativeFunctionClosure>) -> runtime::Gc<NativeRecordData> {
    function.with(|target| match target {
        NativeFunctionClosure::Forward { properties, .. } | NativeFunctionClosure::Target { properties, .. } =>
            properties.as_ref().expect("js-rust: cleared function properties").clone(),
    })
}
/// A variable that a closure shares with the function that declares it.
"#);
    let captures = module.capture_types();
    if captures.is_empty() {
        output.push_str("enum NativeCapture {}\nimpl NativeCapture { fn trace_capture(&self, _: &mut runtime::Tracer<'_>) { match *self {} } }\n");
    } else {
        output.push_str("enum NativeCapture {\n");
        for (id, ty) in captures.iter().enumerate() {
            writeln!(output, "C{id}(runtime::Gc<NativeCell<{ty}>>),").unwrap();
        }
        output.push_str("}\nimpl NativeCapture { fn trace_capture(&self, tracer: &mut runtime::Tracer<'_>) { match self {\n");
        for id in 0..captures.len() {
            writeln!(output, "Self::C{id}(edge) => tracer.edge(edge),").unwrap();
        }
        output.push_str("} } }\n");
    }
    output.push_str(
        "fn native_cleared_capture() -> ! { panic!(\"js-rust: cleared function capture\") }\n",
    );
    for (id, ty) in captures.iter().enumerate() {
        writeln!(output, "fn native_capture_{id}(captures: &[NativeCapture], index: usize) -> runtime::Gc<NativeCell<{ty}>> {{ match captures.get(index) {{ Some(NativeCapture::C{id}(cell)) => cell.clone(), _ => native_cleared_capture() }} }}").unwrap();
    }
    let targets = targets_by_type(module);
    for ty in module.function_types() {
        let Type::Func { params, ret, rest } = ty else {
            unreachable!()
        };
        let name = type_name(ty, module);
        let targets = targets.get(ty).map_or(&[][..], Vec::as_slice);
        let storage = Storage::of(targets);
        let shared = storage.type_name();
        writeln!(output, "type {name} = {shared};").unwrap();
        writeln!(
            output,
            "use self::properties_{} as properties_{name};",
            storage.name()
        )
        .unwrap();
        let arguments = params
            .iter()
            .enumerate()
            .map(|(i, ty)| format!(", p{i}: {}", rust_type(ty.clone(), module)))
            .collect::<String>();
        let forwarded = (0..params.len())
            .map(|i| format!(", p{i}"))
            .collect::<String>();
        let result = rust_type((**ret).clone(), module);
        let forward = forward_call(params, ret, *rest, module);
        writeln!(output, "fn call_{name}(function: runtime::Gc<{name}>{arguments}) -> {result} {{ call_{name}_with_this(function, NativeValue::Undefined{forwarded}) }}").unwrap();
        let head = format!(
            "fn call_{name}_with_this(function: runtime::Gc<{name}>, receiver: NativeValue{arguments}) -> {result} {{"
        );
        let (bind, pass, accept) = match storage {
            Storage::Forward => {
                writeln!(output, "{head} let original = function.with(|target| match target {{ {shared}::Forward {{ original, .. }} => original.clone() }}); {forward} }}").unwrap();
                continue;
            }
            Storage::Static => (
                format!(
                    "let target = match function.with(|target| match target {{ {shared}::Forward {{ original, .. }} => Err(original.clone()), {shared}::Target {{ target, .. }} => Ok(*target) }}) {{ Ok(target) => target, Err(original) => return {forward} }};"
                ),
                "",
                "",
            ),
            Storage::Closure => (
                format!(
                    "let (target, captures) = match function.with(|target| match target {{ {shared}::Forward {{ original, .. }} => Err(original.clone()), {shared}::Target {{ target, captures, .. }} => Ok((*target, captures.clone())) }}) {{ Ok(target) => target, Err(original) => return {forward} }}; let captures = captures.as_deref().unwrap_or_default();"
                ),
                "captures, ",
                "captures: &[NativeCapture], ",
            ),
        };
        // A signature that thousands of functions share gets one function per
        // group of them, which bounds the work and memory of compiling it.
        const GROUP: usize = 128;
        let arm =
            |(index, function): &(usize, &Function)| target_arm(*index, function, params, module);
        let unknown = "_ => unreachable!(\"validated function target\"),";
        if targets.len() <= GROUP {
            let arms = targets.iter().map(arm).collect::<String>();
            writeln!(
                output,
                "{head} {bind} match target {{\n{arms}{unknown} }} }}"
            )
            .unwrap();
            continue;
        }
        let mut groups = String::new();
        for (group, targets) in targets.chunks(GROUP).enumerate() {
            let arms = targets.iter().map(arm).collect::<String>();
            writeln!(output, "fn call_{name}_group_{group}(target: usize, {accept}receiver: NativeValue{arguments}) -> {result} {{ match target {{\n{arms}{unknown} }} }}").unwrap();
            let (first, last) = (targets[0].0, targets[targets.len() - 1].0);
            writeln!(
                groups,
                "{first}..={last} => call_{name}_group_{group}(target, {pass}receiver{forwarded}),"
            )
            .unwrap();
        }
        writeln!(
            output,
            "{head} {bind} match target {{\n{groups}{unknown} }} }}"
        )
        .unwrap();
    }
    for (index, function) in module.functions.iter().enumerate().filter(|(_, function)| {
        module.callable_function(&function.name) && function.captures.is_none()
    }) {
        let ty = signature(function);
        let name = type_name(&ty, module);
        let captures = match Storage::of(&targets[&ty]) {
            Storage::Closure => "captures: None, ",
            _ => "",
        };
        // Each caller used to compile its own lazy closure and allocation.
        // Only the factory is shared. Every declaration keeps its own slot.
        writeln!(output, "thread_local! {{ static FN_{index}: std::cell::RefCell<Option<runtime::Gc<{name}>>> = const {{ std::cell::RefCell::new(None) }}; }}").unwrap();
        writeln!(output, "fn native_function_{index}() -> runtime::Gc<{name}> {{ FN_{index}.with(|slot| slot.borrow_mut().get_or_insert_with(|| runtime::Gc::new({name}::Target {{ target: {index}, {captures}properties: Some(native_function_properties_new()) }})).clone()) }}").unwrap();
    }
    output.push_str("fn clear_function_storage() {\n");
    for (index, _) in module.functions.iter().enumerate().filter(|(_, function)| {
        module.callable_function(&function.name) && function.captures.is_none()
    }) {
        writeln!(
            output,
            "FN_{index}.with(|slot| {{ slot.borrow_mut().take(); }});"
        )
        .unwrap();
    }
    output.push_str("}\n");
}
pub(super) fn closure(fn_name: &str, captures: &[String], module: &Emission<'_>) -> String {
    let index = module.function_index(fn_name);
    let Some(types) = &module.functions[index].captures else {
        return format!("native_function_{index}()");
    };
    let captures = captures
        .iter()
        .zip(types)
        .map(|(id, capture)| {
            let kind = module.capture_id(&rust_type(capture.r#type.clone(), module));
            format!("NativeCapture::C{kind}({id}.clone())")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("native_closure_new({index}, std::rc::Rc::new([{captures}]))")
}
