// WebAssembly (MVP core) for `WebAssembly.instantiate`: a decoder and an
// interpreter over the module's bytecode. Linear memory is the same shared
// byte storage typed array views use, so `new Uint8Array(memory.buffer)`
// aliases the instance memory exactly as in JavaScript. Supported: all MVP
// control and numeric instructions, sign extension, saturating truncation and
// bulk memory fill/copy/init. Imported memories and tables are not ported.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WasmType {
    I32,
    I64,
    F32,
    F64,
    ExternRef,
}

// An external reference is a live host value. Each clone owns and traces its
// own reference, including when the host object points back at this instance.
trait WasmHostValue: Any {
    fn duplicate(&self) -> WasmExternRef;
    fn trace_host(&self, tracer: &mut Tracer<'_>);
}

impl<T: HeapValue> WasmHostValue for T {
    fn duplicate(&self) -> WasmExternRef {
        WasmExternRef::new(self.clone())
    }

    fn trace_host(&self, tracer: &mut Tracer<'_>) {
        self.trace_value(tracer);
    }
}

pub struct WasmExternRef(Box<dyn WasmHostValue>);

impl WasmExternRef {
    pub fn new<T: HeapValue>(value: T) -> Self {
        Self(Box::new(value))
    }

    pub fn get<T: HeapValue>(&self) -> Option<&T> {
        (&*self.0 as &dyn Any).downcast_ref()
    }
}

impl Clone for WasmExternRef {
    fn clone(&self) -> Self {
        self.0.duplicate()
    }
}

impl std::fmt::Debug for WasmExternRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("externref")
    }
}

#[derive(Clone, Debug)]
pub enum WasmValue {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    ExternRef(Option<WasmExternRef>),
    FuncRef(Option<u32>),
}

impl WasmValue {
    fn zero(ty: WasmType) -> Self {
        match ty {
            WasmType::I32 => WasmValue::I32(0),
            WasmType::I64 => WasmValue::I64(0),
            WasmType::F32 => WasmValue::F32(0.0),
            WasmType::F64 => WasmValue::F64(0.0),
            WasmType::ExternRef => WasmValue::ExternRef(None),
        }
    }
    fn i32(self) -> i32 {
        match self {
            WasmValue::I32(value) => value,
            _ => wasm_trap("type mismatch"),
        }
    }
    fn i64(self) -> i64 {
        match self {
            WasmValue::I64(value) => value,
            _ => wasm_trap("type mismatch"),
        }
    }
    fn f32(self) -> f32 {
        match self {
            WasmValue::F32(value) => value,
            _ => wasm_trap("type mismatch"),
        }
    }
    fn f64(self) -> f64 {
        match self {
            WasmValue::F64(value) => value,
            _ => wasm_trap("type mismatch"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WasmFuncType {
    pub params: Vec<WasmType>,
    pub results: Vec<WasmType>,
}

#[derive(Clone, Copy, Debug)]
pub struct WasmLimits {
    pub min: u32,
    pub max: Option<u32>,
}

#[derive(Clone, Debug)]
pub enum WasmImportKind {
    Func(usize),
    Table(WasmLimits),
    Memory(WasmLimits),
    Global(WasmType, bool),
}

#[derive(Clone, Debug)]
pub struct WasmImport {
    pub module: String,
    pub name: String,
    pub kind: WasmImportKind,
}

/// Export kinds as in the binary format: 0 function, 1 table, 2 memory,
/// 3 global.
#[derive(Clone, Debug)]
pub struct WasmExport {
    pub name: String,
    pub kind: u8,
    pub index: u32,
}

#[derive(Clone, Debug)]
enum WasmInit {
    Value(WasmValue),
    Global(u32),
}

struct WasmCode {
    locals: Vec<WasmType>,
    body: Vec<u8>,
    /// Block/loop/if opcode position -> matching `end` position.
    ends: HashMap<usize, usize>,
    /// If opcode position -> its `else` position.
    elses: HashMap<usize, usize>,
}

struct WasmElement {
    offset: WasmInit,
    functions: Vec<u32>,
}

struct WasmData {
    /// None for a passive segment (memory.init).
    offset: Option<WasmInit>,
    bytes: Vec<u8>,
}

pub struct WasmModule {
    types: Vec<WasmFuncType>,
    imports: Vec<WasmImport>,
    /// Type index of every function, imported functions first.
    functions: Vec<usize>,
    imported_functions: usize,
    imported_globals: usize,
    codes: Vec<WasmCode>,
    tables: Vec<(WasmTableKind, WasmLimits)>,
    memory: Option<WasmLimits>,
    globals: Vec<(WasmType, bool, WasmInit)>,
    global_types: Vec<(WasmType, bool)>,
    exports: Vec<WasmExport>,
    start: Option<u32>,
    elements: Vec<WasmElement>,
    data: Vec<WasmData>,
}

const WASM_PAGE: usize = 65536;
const WASM_MAX_PAGES: u32 = 32768; // 2 GiB, V8's limit for wasm32 memories.
const WASM_MAX_DEPTH: usize = 160;

fn wasm_error(name: &str, message: String) -> ! {
    throw_value(JsError {
        identity: Rc::new(()),
        name: name.to_owned(),
        message,
        code: None,
        cause: None,
        dom: None,
    })
}

fn wasm_trap(message: &str) -> ! {
    wasm_error("RuntimeError", message.to_owned())
}

fn wasm_compile_error(message: &str) -> ! {
    wasm_error("CompileError", format!("WebAssembly.Module(): {message}"))
}

struct WasmReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl WasmReader<'_> {
    fn byte(&mut self) -> u8 {
        let Some(byte) = self.bytes.get(self.pos).copied() else {
            wasm_compile_error("unexpected end of module")
        };
        self.pos += 1;
        byte
    }
    fn uleb(&mut self) -> u64 {
        let mut result = 0u64;
        let mut shift = 0;
        loop {
            let byte = self.byte();
            if shift < 64 {
                result |= u64::from(byte & 0x7f) << shift;
            }
            shift += 7;
            if byte & 0x80 == 0 {
                return result;
            }
            if shift > 70 {
                wasm_compile_error("invalid LEB128");
            }
        }
    }
    fn u32(&mut self) -> u32 {
        let value = self.uleb();
        u32::try_from(value).unwrap_or_else(|_| wasm_compile_error("integer too large"))
    }
    fn sleb(&mut self) -> i64 {
        let mut result = 0i64;
        let mut shift = 0u32;
        loop {
            let byte = self.byte();
            if shift < 64 {
                result |= i64::from(byte & 0x7f) << shift;
            }
            shift += 7;
            if byte & 0x80 == 0 {
                if shift < 64 && byte & 0x40 != 0 {
                    result |= -1i64 << shift;
                }
                return result;
            }
            if shift > 70 {
                wasm_compile_error("invalid LEB128");
            }
        }
    }
    fn take(&mut self, length: usize) -> &[u8] {
        let end = self.pos.checked_add(length).filter(|end| *end <= self.bytes.len());
        let Some(end) = end else {
            wasm_compile_error("unexpected end of module")
        };
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        slice
    }
    fn name(&mut self) -> String {
        let length = self.u32() as usize;
        String::from_utf8(self.take(length).to_vec())
            .unwrap_or_else(|_| wasm_compile_error("invalid UTF-8 name"))
    }
    fn value_type(&mut self) -> WasmType {
        match self.byte() {
            0x7f => WasmType::I32,
            0x7e => WasmType::I64,
            0x7d => WasmType::F32,
            0x7c => WasmType::F64,
            0x6f => WasmType::ExternRef,
            other => wasm_compile_error(&format!("unsupported value type 0x{other:02x}")),
        }
    }
    fn table_kind(&mut self) -> WasmTableKind {
        match self.byte() {
            0x70 => WasmTableKind::Function,
            0x6f => WasmTableKind::External,
            other => wasm_compile_error(&format!("unsupported reference type 0x{other:02x}")),
        }
    }
    fn limits(&mut self) -> WasmLimits {
        let flags = self.byte();
        let min = self.u32();
        let max = (flags & 1 != 0).then(|| self.u32());
        WasmLimits { min, max }
    }
    fn init(&mut self) -> WasmInit {
        let value = match self.byte() {
            0x41 => WasmInit::Value(WasmValue::I32(self.sleb() as i32)),
            0x42 => WasmInit::Value(WasmValue::I64(self.sleb())),
            0x43 => {
                let bytes: [u8; 4] = self.take(4).try_into().expect("four bytes");
                WasmInit::Value(WasmValue::F32(f32::from_le_bytes(bytes)))
            }
            0x44 => {
                let bytes: [u8; 8] = self.take(8).try_into().expect("eight bytes");
                WasmInit::Value(WasmValue::F64(f64::from_le_bytes(bytes)))
            }
            0x23 => WasmInit::Global(self.u32()),
            0xd0 => WasmInit::Value(self.table_kind().null()),
            0xd2 => WasmInit::Value(WasmValue::FuncRef(Some(self.u32()))),
            other => wasm_compile_error(&format!("unsupported constant expression 0x{other:02x}")),
        };
        if self.byte() != 0x0b {
            wasm_compile_error("constant expression must end");
        }
        value
    }
}

/// Skip one instruction's immediates (for the block structure scan).
fn wasm_skip_immediates(reader: &mut WasmReader<'_>, opcode: u8) {
    match opcode {
        0x02..=0x04 => {
            let block_type = reader.bytes.get(reader.pos).copied().unwrap_or(0x40);
            if block_type == 0x40 || (0x7c..=0x7f).contains(&block_type) {
                reader.pos += 1;
            } else {
                reader.sleb();
            }
        }
        0x0c | 0x0d | 0x10 | 0x20..=0x26 | 0xd0 | 0xd2 => {
            reader.u32();
        }
        0x0e => {
            let count = reader.u32();
            for _ in 0..=count {
                reader.u32();
            }
        }
        0x11 => {
            reader.u32();
            reader.u32();
        }
        0x1c => {
            let count = reader.u32();
            for _ in 0..count {
                reader.value_type();
            }
        }
        0x28..=0x3e => {
            reader.u32();
            reader.u32();
        }
        0x3f | 0x40 => {
            reader.byte();
        }
        0x41 => {
            reader.sleb();
        }
        0x42 => {
            reader.sleb();
        }
        0x43 => {
            reader.take(4);
        }
        0x44 => {
            reader.take(8);
        }
        0xfc => match reader.u32() {
            0..=7 => {}
            8 => {
                reader.u32();
                reader.byte();
            }
            9 | 15..=17 => {
                reader.u32();
            }
            10 => {
                reader.byte();
                reader.byte();
            }
            11 => {
                reader.byte();
            }
            other => wasm_compile_error(&format!("unsupported instruction 0xfc {other}")),
        },
        0x00 | 0x01 | 0x05 | 0x0b | 0x0f | 0x1a | 0x1b | 0x45..=0xc4 | 0xd1 => {}
        other => wasm_compile_error(&format!("unsupported instruction 0x{other:02x}")),
    }
}

fn wasm_code(locals: Vec<WasmType>, body: Vec<u8>) -> WasmCode {
    let mut ends = HashMap::new();
    let mut elses = HashMap::new();
    let mut open = Vec::new();
    let mut reader = WasmReader { bytes: &body, pos: 0 };
    while reader.pos < body.len() {
        let position = reader.pos;
        let opcode = reader.byte();
        match opcode {
            0x02..=0x04 => open.push(position),
            0x05 => {
                let Some(start) = open.last() else {
                    wasm_compile_error("else without if")
                };
                elses.insert(*start, position);
            }
            0x0b => {
                if let Some(start) = open.pop() {
                    ends.insert(start, position);
                }
            }
            _ => {}
        }
        wasm_skip_immediates(&mut reader, opcode);
    }
    if !open.is_empty() {
        wasm_compile_error("unterminated block");
    }
    WasmCode {
        locals,
        body,
        ends,
        elses,
    }
}

pub fn wasm_compile(bytes: &[u8]) -> Rc<WasmModule> {
    let mut reader = WasmReader { bytes, pos: 0 };
    if bytes.len() < 8 || bytes[0..4] != [0x00, 0x61, 0x73, 0x6d] {
        wasm_compile_error("expected magic word 00 61 73 6d");
    }
    if bytes[4..8] != [0x01, 0x00, 0x00, 0x00] {
        wasm_compile_error("expected version 01 00 00 00");
    }
    reader.pos = 8;
    let mut module = WasmModule {
        types: Vec::new(),
        imports: Vec::new(),
        functions: Vec::new(),
        imported_functions: 0,
        imported_globals: 0,
        codes: Vec::new(),
        tables: Vec::new(),
        memory: None,
        globals: Vec::new(),
        global_types: Vec::new(),
        exports: Vec::new(),
        start: None,
        elements: Vec::new(),
        data: Vec::new(),
    };
    let mut declared_functions = Vec::new();
    while reader.pos < bytes.len() {
        let id = reader.byte();
        let size = reader.u32() as usize;
        let section = reader.take(size).to_vec();
        let mut section = WasmReader {
            bytes: &section,
            pos: 0,
        };
        match id {
            0 => {}
            1 => {
                for _ in 0..section.u32() {
                    if section.byte() != 0x60 {
                        wasm_compile_error("expected function type");
                    }
                    let params = (0..section.u32()).map(|_| section.value_type()).collect();
                    let results = (0..section.u32()).map(|_| section.value_type()).collect();
                    module.types.push(WasmFuncType { params, results });
                }
            }
            2 => {
                for _ in 0..section.u32() {
                    let module_name = section.name();
                    let name = section.name();
                    let kind = match section.byte() {
                        0 => {
                            let index = section.u32() as usize;
                            module.functions.push(index);
                            module.imported_functions += 1;
                            WasmImportKind::Func(index)
                        }
                        1 => {
                            section.byte();
                            WasmImportKind::Table(section.limits())
                        }
                        2 => WasmImportKind::Memory(section.limits()),
                        3 => {
                            let ty = section.value_type();
                            let mutable = section.byte() == 1;
                            module.global_types.push((ty, mutable));
                            module.imported_globals += 1;
                            WasmImportKind::Global(ty, mutable)
                        }
                        other => wasm_compile_error(&format!("invalid import kind {other}")),
                    };
                    module.imports.push(WasmImport {
                        module: module_name,
                        name,
                        kind,
                    });
                }
            }
            3 => {
                for _ in 0..section.u32() {
                    let index = section.u32() as usize;
                    declared_functions.push(index);
                    module.functions.push(index);
                }
            }
            4 => {
                for _ in 0..section.u32() {
                    let kind = section.table_kind();
                    module.tables.push((kind, section.limits()));
                }
            }
            5 => {
                for _ in 0..section.u32() {
                    module.memory = Some(section.limits());
                }
            }
            6 => {
                for _ in 0..section.u32() {
                    let ty = section.value_type();
                    let mutable = section.byte() == 1;
                    let init = section.init();
                    module.global_types.push((ty, mutable));
                    module.globals.push((ty, mutable, init));
                }
            }
            7 => {
                for _ in 0..section.u32() {
                    let name = section.name();
                    let kind = section.byte();
                    let index = section.u32();
                    module.exports.push(WasmExport { name, kind, index });
                }
            }
            8 => module.start = Some(section.u32()),
            9 => {
                for _ in 0..section.u32() {
                    let flags = section.u32();
                    if flags != 0 {
                        wasm_compile_error("only active function-index element segments are supported");
                    }
                    let offset = section.init();
                    let functions = (0..section.u32()).map(|_| section.u32()).collect();
                    module.elements.push(WasmElement { offset, functions });
                }
            }
            10 => {
                let count = section.u32() as usize;
                if count != declared_functions.len() {
                    wasm_compile_error("function and code section have inconsistent lengths");
                }
                for _ in 0..count {
                    let size = section.u32() as usize;
                    let body = section.take(size).to_vec();
                    let mut body_reader = WasmReader { bytes: &body, pos: 0 };
                    let mut locals = Vec::new();
                    for _ in 0..body_reader.u32() {
                        let count = body_reader.u32();
                        if count > 50_000 {
                            wasm_compile_error("too many locals");
                        }
                        let ty = body_reader.value_type();
                        locals.extend(std::iter::repeat_n(ty, count as usize));
                    }
                    let code = body[body_reader.pos..].to_vec();
                    module.codes.push(wasm_code(locals, code));
                }
            }
            11 => {
                for _ in 0..section.u32() {
                    match section.u32() {
                        0 => {
                            let offset = section.init();
                            let length = section.u32() as usize;
                            let bytes = section.take(length).to_vec();
                            module.data.push(WasmData {
                                offset: Some(offset),
                                bytes,
                            });
                        }
                        1 => {
                            let length = section.u32() as usize;
                            let bytes = section.take(length).to_vec();
                            module.data.push(WasmData { offset: None, bytes });
                        }
                        2 => {
                            section.u32();
                            let offset = section.init();
                            let length = section.u32() as usize;
                            let bytes = section.take(length).to_vec();
                            module.data.push(WasmData {
                                offset: Some(offset),
                                bytes,
                            });
                        }
                        other => wasm_compile_error(&format!("invalid data segment kind {other}")),
                    }
                }
            }
            12 => {}
            other => wasm_compile_error(&format!("unknown section code 0x{other:x}")),
        }
    }
    if module.codes.len() != declared_functions.len() {
        wasm_compile_error("function and code section have inconsistent lengths");
    }
    if module.functions.iter().any(|index| *index >= module.types.len()) {
        wasm_compile_error("type index out of bounds");
    }
    Rc::new(module)
}

pub fn wasm_module_imports(module: &WasmModule) -> Vec<WasmImport> {
    module.imports.clone()
}

pub fn wasm_module_exports(module: &WasmModule) -> Vec<WasmExport> {
    module.exports.clone()
}

/// A host function: called with the wasm arguments and the result types it
/// must produce.
pub type WasmHostFn = Rc<dyn Fn(&[WasmValue], &[WasmType]) -> Vec<WasmValue>>;

/// Traces the GC values the host functions retain.
pub type WasmTrace = Rc<dyn Fn(&mut Tracer<'_>)>;

pub struct WasmInstanceData {
    module: Rc<WasmModule>,
    memory: Option<Rc<RefCell<Vec<u8>>>>,
    memory_max: u32,
    globals: Vec<WasmValue>,
    tables: Vec<WasmTable>,
    hosts: Vec<WasmHostFn>,
    trace: Option<WasmTrace>,
    buffer: Option<JsBytes<u8>>,
    dropped: Vec<bool>,
}

impl Trace for WasmInstanceData {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        for value in self.globals.iter().chain(self.tables.iter().flat_map(|table| &table.entries)) {
            if let WasmValue::ExternRef(Some(value)) = value {
                value.0.trace_host(tracer);
            }
        }
        if let Some(trace) = &self.trace {
            trace(tracer);
        }
        if let Some(buffer) = &self.buffer {
            tracer.edge(buffer);
        }
    }
}

impl ClearEdges for WasmInstanceData {
    fn clear_edges(&mut self) {
        self.hosts.clear();
        self.globals.clear();
        self.tables.clear();
        self.trace = None;
        self.buffer = None;
    }
}

pub type JsWasmInstance = Gc<WasmInstanceData>;

/// Instantiate a compiled module: `hosts` are the imported functions in
/// import order and `globals` the imported global values. Data and element
/// segments are applied and the start function runs.
pub fn wasm_instantiate(
    module: &Rc<WasmModule>,
    hosts: Vec<WasmHostFn>,
    imported_globals: Vec<WasmValue>,
    trace: Option<WasmTrace>,
) -> JsWasmInstance {
    if module
        .imports
        .iter()
        .any(|import| matches!(import.kind, WasmImportKind::Memory(_) | WasmImportKind::Table(_)))
    {
        throw_error_code(
            "js-rust: WebAssembly modules that import a memory or table are not ported".into(),
            "JSR1031",
        );
    }
    let mut globals = imported_globals;
    for (_, _, init) in &module.globals {
        let value = wasm_init_value(init, &globals);
        globals.push(value);
    }
    let memory_max = module
        .memory
        .map(|limits| limits.max.unwrap_or(WASM_MAX_PAGES).min(WASM_MAX_PAGES))
        .unwrap_or(0);
    let memory = module.memory.map(|limits| {
        if limits.min > memory_max {
            wasm_error("RangeError", "WebAssembly.Instance(): Out of memory: Cannot allocate Wasm memory for new instance".into());
        }
        Rc::new(RefCell::new(vec![0u8; limits.min as usize * WASM_PAGE]))
    });
    let mut tables: Vec<_> = module.tables.iter()
        .map(|&(kind, limits)| WasmTable::new(kind, limits))
        .collect();
    for element in &module.elements {
        let table = &mut tables.first_mut()
            .filter(|table| table.kind == WasmTableKind::Function)
            .unwrap_or_else(|| wasm_compile_error("missing function table")).entries;
        let offset = wasm_init_value(&element.offset, &globals).i32() as u32 as usize;
        if offset + element.functions.len() > table.len() {
            wasm_error("LinkError", "WebAssembly.Instance(): table initializer is out of bounds".into());
        }
        for (index, function) in element.functions.iter().enumerate() {
            table[offset + index] = WasmValue::FuncRef(Some(*function));
        }
    }
    if let Some(memory) = &memory {
        let mut memory = memory.borrow_mut();
        for data in &module.data {
            let Some(offset) = &data.offset else {
                continue;
            };
            let offset = wasm_init_value(offset, &globals).i32() as u32 as usize;
            if offset + data.bytes.len() > memory.len() {
                wasm_error("LinkError", "WebAssembly.Instance(): data segment is out of bounds".into());
            }
            memory[offset..offset + data.bytes.len()].copy_from_slice(&data.bytes);
        }
    }
    let dropped = module.data.iter().map(|data| data.offset.is_some()).collect();
    let instance = Gc::new(WasmInstanceData {
        module: module.clone(),
        memory,
        memory_max,
        globals,
        tables,
        hosts,
        trace,
        buffer: None,
        dropped,
    });
    if let Some(start) = module.start {
        wasm_invoke(&instance, start as usize, Vec::new(), 0);
    }
    instance
}

fn wasm_init_value(init: &WasmInit, globals: &[WasmValue]) -> WasmValue {
    match init {
        WasmInit::Value(value) => value.clone(),
        WasmInit::Global(index) => globals
            .get(*index as usize)
            .cloned()
            .unwrap_or_else(|| wasm_compile_error("global index out of bounds")),
    }
}

pub fn wasm_instance_exports(instance: &JsWasmInstance) -> Vec<WasmExport> {
    instance.with(|data| data.module.exports.clone())
}

pub fn wasm_function_type(instance: &JsWasmInstance, function: usize) -> WasmFuncType {
    instance.with(|data| data.module.types[data.module.functions[function]].clone())
}

/// Call a function of the instance (an export, or a table entry).
pub fn wasm_call(instance: &JsWasmInstance, function: usize, args: Vec<WasmValue>) -> Vec<WasmValue> {
    wasm_invoke(instance, function, args, 0)
}

/// `memory.buffer`: an ArrayBuffer over the live linear memory. The same
/// object is returned until the memory grows.
pub fn wasm_memory_buffer(instance: &JsWasmInstance) -> JsBytes<u8> {
    let (memory, cached) = instance.with(|data| (data.memory.clone(), data.buffer.clone()));
    let Some(memory) = memory else {
        throw_type_error("js-rust: this WebAssembly instance has no memory".into());
    };
    let length = memory.borrow().len();
    if let Some(cached) = cached
        && bytes_len(&cached) as usize == length
    {
        return cached;
    }
    let buffer = bytes_shared_storage(memory, length);
    instance.with_mut(|data| data.buffer = Some(buffer.clone()));
    buffer
}

/// `memory.grow(delta)` / the `memory.grow` instruction: the previous size
/// in pages, or None when the memory cannot grow.
pub fn wasm_memory_grow(instance: &JsWasmInstance, delta: u32) -> Option<u32> {
    let (memory, max) = instance.with(|data| (data.memory.clone(), data.memory_max));
    let memory = memory?;
    let mut storage = memory.borrow_mut();
    let pages = (storage.len() / WASM_PAGE) as u32;
    let next = pages.checked_add(delta).filter(|next| *next <= max)?;
    storage.resize(next as usize * WASM_PAGE, 0);
    Some(pages)
}

pub fn wasm_memory_pages(instance: &JsWasmInstance) -> u32 {
    instance.with(|data| {
        data.memory
            .as_ref()
            .map(|memory| (memory.borrow().len() / WASM_PAGE) as u32)
            .unwrap_or(0)
    })
}

pub fn wasm_global_get(instance: &JsWasmInstance, index: usize) -> WasmValue {
    instance.with(|data| data.globals[index].clone())
}

pub fn wasm_global_type(instance: &JsWasmInstance, index: usize) -> (WasmType, bool) {
    instance.with(|data| data.module.global_types[index])
}

pub fn wasm_global_set(instance: &JsWasmInstance, index: usize, value: WasmValue) {
    instance.with_mut(|data| data.globals[index] = value);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WasmTableKind {
    Function,
    External,
}

impl WasmTableKind {
    fn null(self) -> WasmValue {
        match self {
            Self::Function => WasmValue::FuncRef(None),
            Self::External => WasmValue::ExternRef(None),
        }
    }

    fn accepts(self, value: &WasmValue) -> bool {
        matches!((self, value),
            (Self::Function, WasmValue::FuncRef(_)) | (Self::External, WasmValue::ExternRef(_)))
    }
}

struct WasmTable {
    kind: WasmTableKind,
    max: usize,
    entries: Vec<WasmValue>,
}

impl WasmTable {
    fn new(kind: WasmTableKind, limits: WasmLimits) -> Self {
        const MAX_ENTRIES: u32 = 10_000_000;
        let max = limits.max.unwrap_or(MAX_ENTRIES).min(MAX_ENTRIES);
        if limits.min > max {
            wasm_error("RangeError", "WebAssembly.Instance(): table exceeds maximum size".into());
        }
        Self {
            kind,
            max: max as usize,
            entries: vec![kind.null(); limits.min as usize],
        }
    }
}

pub fn wasm_table_is_external(instance: &JsWasmInstance, table: u32) -> bool {
    instance.with(|data| data.tables.get(table as usize)
        .is_some_and(|t| t.kind == WasmTableKind::External))
}

pub fn wasm_table_size(instance: &JsWasmInstance, table: u32) -> usize {
    instance.with(|data| data.tables.get(table as usize).map_or(0, |t| t.entries.len()))
}

pub fn wasm_table_read(instance: &JsWasmInstance, table: u32, index: usize) -> Option<WasmValue> {
    instance.with(|data| data.tables.get(table as usize)?.entries.get(index).cloned())
}

pub fn wasm_table_write(instance: &JsWasmInstance, table: u32, index: usize, value: WasmValue) -> bool {
    instance.with_mut(|data| {
        let Some(table) = data.tables.get_mut(table as usize) else { return false };
        if !table.kind.accepts(&value) { return false; }
        let Some(slot) = table.entries.get_mut(index) else { return false };
        *slot = value;
        true
    })
}

pub fn wasm_table_grow(instance: &JsWasmInstance, table: u32, delta: u32, value: WasmValue) -> Option<usize> {
    instance.with_mut(|data| {
        let table = data.tables.get_mut(table as usize)?;
        let previous = table.entries.len();
        let next = previous.checked_add(delta as usize)?;
        if next > table.max || !table.kind.accepts(&value) { return None; }
        table.entries.try_reserve(delta as usize).ok()?;
        table.entries.resize(next, value);
        Some(previous)
    })
}

// Preserve the table-zero API used by earlier generated programs.
pub fn wasm_table_length(instance: &JsWasmInstance) -> usize {
    wasm_table_size(instance, 0)
}

pub fn wasm_table_get(instance: &JsWasmInstance, index: usize) -> Option<Option<u32>> {
    match wasm_table_read(instance, 0, index)? {
        WasmValue::FuncRef(function) => Some(function),
        _ => None,
    }
}

struct WasmLabel {
    is_loop: bool,
    start: usize,
    end: usize,
    height: usize,
    arity: usize,
}

fn wasm_block_type(module: &WasmModule, reader: &mut WasmReader<'_>) -> (usize, usize) {
    let byte = reader.bytes[reader.pos];
    if byte == 0x40 {
        reader.pos += 1;
        return (0, 0);
    }
    if matches!(byte, 0x6f | 0x70 | 0x7c..=0x7f) {
        reader.pos += 1;
        return (0, 1);
    }
    let index = reader.sleb() as usize;
    let ty = &module.types[index];
    (ty.params.len(), ty.results.len())
}

fn wasm_invoke(instance: &JsWasmInstance, function: usize, args: Vec<WasmValue>, depth: usize) -> Vec<WasmValue> {
    if depth > WASM_MAX_DEPTH {
        wasm_error("RangeError", "Maximum call stack size exceeded".into());
    }
    let module = instance.with(|data| data.module.clone());
    let ty = &module.types[module.functions[function]];
    if function < module.imported_functions {
        let host = instance.with(|data| data.hosts.get(function).cloned());
        let Some(host) = host else {
            wasm_error("LinkError", "WebAssembly.Instance(): function import requires a callable".into());
        };
        let results = host(&args, &ty.results);
        if results.len() != ty.results.len() {
            wasm_trap("type mismatch");
        }
        return results;
    }
    let code = &module.codes[function - module.imported_functions];
    let mut locals = args;
    locals.extend(code.locals.iter().map(|ty| WasmValue::zero(*ty)));
    let memory = instance.with(|data| data.memory.clone());
    let mut stack: Vec<WasmValue> = Vec::new();
    let mut labels: Vec<WasmLabel> = Vec::new();
    let mut reader = WasmReader {
        bytes: &code.body,
        pos: 0,
    };
    let result_count = ty.results.len();

    macro_rules! pop {
        () => {
            stack.pop().unwrap_or_else(|| wasm_trap("stack underflow"))
        };
    }
    macro_rules! binary {
        ($get:ident, $wrap:ident, |$a:ident, $b:ident| $body:expr) => {{
            let $b = pop!().$get();
            let $a = pop!().$get();
            stack.push(WasmValue::$wrap($body));
        }};
    }
    macro_rules! compare {
        ($get:ident, |$a:ident, $b:ident| $body:expr) => {{
            let $b = pop!().$get();
            let $a = pop!().$get();
            stack.push(WasmValue::I32(i32::from($body)));
        }};
    }
    macro_rules! unary {
        ($get:ident, $wrap:ident, |$a:ident| $body:expr) => {{
            let $a = pop!().$get();
            stack.push(WasmValue::$wrap($body));
        }};
    }

    let branch = |labels: &mut Vec<WasmLabel>, stack: &mut Vec<WasmValue>, depth: usize| -> Option<usize> {
        let index = labels.len().checked_sub(depth + 1)?;
        let label = &labels[index];
        let arity = label.arity;
        let values = stack.split_off(stack.len() - arity);
        stack.truncate(label.height);
        stack.extend(values);
        if label.is_loop {
            let start = label.start;
            labels.truncate(index + 1);
            Some(start)
        } else {
            let end = label.end + 1;
            labels.truncate(index);
            Some(end)
        }
    };

    loop {
        if reader.pos >= code.body.len() {
            break;
        }
        let position = reader.pos;
        let opcode = reader.byte();
        match opcode {
            0x00 => wasm_trap("unreachable"),
            0x01 => {}
            0x02 | 0x03 => {
                let (params, results) = wasm_block_type(&module, &mut reader);
                let is_loop = opcode == 0x03;
                labels.push(WasmLabel {
                    is_loop,
                    start: reader.pos,
                    end: code.ends[&position],
                    height: stack.len() - params,
                    arity: if is_loop { params } else { results },
                });
            }
            0x04 => {
                let (params, results) = wasm_block_type(&module, &mut reader);
                let condition = pop!().i32();
                let end = code.ends[&position];
                let label = WasmLabel {
                    is_loop: false,
                    start: reader.pos,
                    end,
                    height: stack.len() - params,
                    arity: results,
                };
                if condition != 0 {
                    labels.push(label);
                } else if let Some(other) = code.elses.get(&position) {
                    labels.push(label);
                    reader.pos = other + 1;
                } else {
                    reader.pos = end + 1;
                }
            }
            0x05 => {
                // End of a taken `then` arm: continue after the matching end.
                let label = labels.pop().unwrap_or_else(|| wasm_trap("else without if"));
                reader.pos = label.end + 1;
            }
            0x0b => {
                if labels.pop().is_none() {
                    break;
                }
            }
            0x0c => {
                let depth_index = reader.u32() as usize;
                match branch(&mut labels, &mut stack, depth_index) {
                    Some(target) => reader.pos = target,
                    None => break,
                }
            }
            0x0d => {
                let depth_index = reader.u32() as usize;
                if pop!().i32() != 0 {
                    match branch(&mut labels, &mut stack, depth_index) {
                        Some(target) => reader.pos = target,
                        None => break,
                    }
                }
            }
            0x0e => {
                let count = reader.u32() as usize;
                let targets = (0..count).map(|_| reader.u32() as usize).collect::<Vec<_>>();
                let default = reader.u32() as usize;
                let index = pop!().i32() as u32 as usize;
                let depth_index = targets.get(index).copied().unwrap_or(default);
                match branch(&mut labels, &mut stack, depth_index) {
                    Some(target) => reader.pos = target,
                    None => break,
                }
            }
            0x0f => break,
            0x10 => {
                let callee = reader.u32() as usize;
                let callee_type = &module.types[module.functions[callee]];
                let args = stack.split_off(stack.len() - callee_type.params.len());
                let results = wasm_invoke(instance, callee, args, depth + 1);
                stack.extend(results);
            }
            0x11 => {
                let type_index = reader.u32() as usize;
                let table = reader.u32();
                let slot = pop!().i32() as u32 as usize;
                let callee = match wasm_table_read(instance, table, slot) {
                    None => wasm_trap("table index is out of bounds"),
                    Some(WasmValue::FuncRef(Some(callee))) if (callee as usize) < module.functions.len() => callee as usize,
                    _ => wasm_trap("null function or function signature mismatch"),
                };
                if module.types[module.functions[callee]] != module.types[type_index] {
                    wasm_trap("null function or function signature mismatch");
                }
                let args = stack.split_off(stack.len() - module.types[type_index].params.len());
                let results = wasm_invoke(instance, callee, args, depth + 1);
                stack.extend(results);
            }
            0x1a => {
                pop!();
            }
            0x1b | 0x1c => {
                if opcode == 0x1c {
                    for _ in 0..reader.u32() {
                        reader.value_type();
                    }
                }
                let condition = pop!().i32();
                let second = pop!();
                let first = pop!();
                stack.push(if condition != 0 { first } else { second });
            }
            0x20 => {
                let index = reader.u32() as usize;
                stack.push(locals[index].clone());
            }
            0x21 => {
                let index = reader.u32() as usize;
                locals[index] = pop!();
            }
            0x22 => {
                let index = reader.u32() as usize;
                locals[index] = stack.last().cloned().unwrap_or_else(|| wasm_trap("stack underflow"));
            }
            0x23 => {
                let index = reader.u32() as usize;
                stack.push(instance.with(|data| data.globals[index].clone()));
            }
            0x24 => {
                let index = reader.u32() as usize;
                let value = pop!();
                instance.with_mut(|data| data.globals[index] = value);
            }
            0x25 => {
                let table = reader.u32();
                let index = pop!().i32() as u32 as usize;
                stack.push(wasm_table_read(instance, table, index)
                    .unwrap_or_else(|| wasm_trap("table index is out of bounds")));
            }
            0x26 => {
                let table = reader.u32();
                let value = pop!();
                let index = pop!().i32() as u32 as usize;
                if !wasm_table_write(instance, table, index, value) {
                    wasm_trap("table index is out of bounds");
                }
            }
            0x28..=0x35 => {
                reader.u32();
                let offset = u64::from(reader.u32());
                let address = u64::from(pop!().i32() as u32) + offset;
                let width = match opcode {
                    0x28 | 0x2a => 4,
                    0x29 | 0x2b => 8,
                    0x2c | 0x2d | 0x30 | 0x31 => 1,
                    0x2e | 0x2f | 0x32 | 0x33 => 2,
                    _ => 4,
                };
                let mut bytes = [0u8; 8];
                {
                    let memory = memory.as_ref().unwrap_or_else(|| wasm_trap("memory access out of bounds"));
                    let memory = memory.borrow();
                    let start = address as usize;
                    if address + width as u64 > memory.len() as u64 {
                        wasm_trap("memory access out of bounds");
                    }
                    bytes[..width].copy_from_slice(&memory[start..start + width]);
                }
                let u = u64::from_le_bytes(bytes);
                stack.push(match opcode {
                    0x28 => WasmValue::I32(u as u32 as i32),
                    0x29 => WasmValue::I64(u as i64),
                    0x2a => WasmValue::F32(f32::from_bits(u as u32)),
                    0x2b => WasmValue::F64(f64::from_bits(u)),
                    0x2c => WasmValue::I32(i32::from(u as u8 as i8)),
                    0x2d => WasmValue::I32(i32::from(u as u8)),
                    0x2e => WasmValue::I32(i32::from(u as u16 as i16)),
                    0x2f => WasmValue::I32(i32::from(u as u16)),
                    0x30 => WasmValue::I64(i64::from(u as u8 as i8)),
                    0x31 => WasmValue::I64(i64::from(u as u8)),
                    0x32 => WasmValue::I64(i64::from(u as u16 as i16)),
                    0x33 => WasmValue::I64(i64::from(u as u16)),
                    0x34 => WasmValue::I64(i64::from(u as u32 as i32)),
                    _ => WasmValue::I64(i64::from(u as u32)),
                });
            }
            0x36..=0x3e => {
                reader.u32();
                let offset = u64::from(reader.u32());
                let value = pop!();
                let address = u64::from(pop!().i32() as u32) + offset;
                let (bits, width): (u64, usize) = match opcode {
                    0x36 => (u64::from(value.i32() as u32), 4),
                    0x37 => (value.i64() as u64, 8),
                    0x38 => (u64::from(value.f32().to_bits()), 4),
                    0x39 => (value.f64().to_bits(), 8),
                    0x3a => (u64::from(value.i32() as u32), 1),
                    0x3b => (u64::from(value.i32() as u32), 2),
                    0x3c => (value.i64() as u64, 1),
                    0x3d => (value.i64() as u64, 2),
                    _ => (value.i64() as u64, 4),
                };
                let memory = memory.as_ref().unwrap_or_else(|| wasm_trap("memory access out of bounds"));
                let mut memory = memory.borrow_mut();
                if address + width as u64 > memory.len() as u64 {
                    wasm_trap("memory access out of bounds");
                }
                let start = address as usize;
                memory[start..start + width].copy_from_slice(&bits.to_le_bytes()[..width]);
            }
            0x3f => {
                reader.byte();
                stack.push(WasmValue::I32(wasm_memory_pages(instance) as i32));
            }
            0x40 => {
                reader.byte();
                let delta = pop!().i32() as u32;
                let previous = wasm_memory_grow(instance, delta).map(|pages| pages as i32).unwrap_or(-1);
                stack.push(WasmValue::I32(previous));
            }
            0x41 => stack.push(WasmValue::I32(reader.sleb() as i32)),
            0x42 => stack.push(WasmValue::I64(reader.sleb())),
            0x43 => {
                let bytes: [u8; 4] = reader.take(4).try_into().expect("four bytes");
                stack.push(WasmValue::F32(f32::from_le_bytes(bytes)));
            }
            0x44 => {
                let bytes: [u8; 8] = reader.take(8).try_into().expect("eight bytes");
                stack.push(WasmValue::F64(f64::from_le_bytes(bytes)));
            }
            0x45 => unary!(i32, I32, |a| i32::from(a == 0)),
            0x46 => compare!(i32, |a, b| a == b),
            0x47 => compare!(i32, |a, b| a != b),
            0x48 => compare!(i32, |a, b| a < b),
            0x49 => compare!(i32, |a, b| (a as u32) < (b as u32)),
            0x4a => compare!(i32, |a, b| a > b),
            0x4b => compare!(i32, |a, b| (a as u32) > (b as u32)),
            0x4c => compare!(i32, |a, b| a <= b),
            0x4d => compare!(i32, |a, b| (a as u32) <= (b as u32)),
            0x4e => compare!(i32, |a, b| a >= b),
            0x4f => compare!(i32, |a, b| (a as u32) >= (b as u32)),
            0x50 => unary!(i64, I32, |a| i32::from(a == 0)),
            0x51 => compare!(i64, |a, b| a == b),
            0x52 => compare!(i64, |a, b| a != b),
            0x53 => compare!(i64, |a, b| a < b),
            0x54 => compare!(i64, |a, b| (a as u64) < (b as u64)),
            0x55 => compare!(i64, |a, b| a > b),
            0x56 => compare!(i64, |a, b| (a as u64) > (b as u64)),
            0x57 => compare!(i64, |a, b| a <= b),
            0x58 => compare!(i64, |a, b| (a as u64) <= (b as u64)),
            0x59 => compare!(i64, |a, b| a >= b),
            0x5a => compare!(i64, |a, b| (a as u64) >= (b as u64)),
            0x5b => compare!(f32, |a, b| a == b),
            0x5c => compare!(f32, |a, b| a != b),
            0x5d => compare!(f32, |a, b| a < b),
            0x5e => compare!(f32, |a, b| a > b),
            0x5f => compare!(f32, |a, b| a <= b),
            0x60 => compare!(f32, |a, b| a >= b),
            0x61 => compare!(f64, |a, b| a == b),
            0x62 => compare!(f64, |a, b| a != b),
            0x63 => compare!(f64, |a, b| a < b),
            0x64 => compare!(f64, |a, b| a > b),
            0x65 => compare!(f64, |a, b| a <= b),
            0x66 => compare!(f64, |a, b| a >= b),
            0x67 => unary!(i32, I32, |a| a.leading_zeros() as i32),
            0x68 => unary!(i32, I32, |a| a.trailing_zeros() as i32),
            0x69 => unary!(i32, I32, |a| a.count_ones() as i32),
            0x6a => binary!(i32, I32, |a, b| a.wrapping_add(b)),
            0x6b => binary!(i32, I32, |a, b| a.wrapping_sub(b)),
            0x6c => binary!(i32, I32, |a, b| a.wrapping_mul(b)),
            0x6d => binary!(i32, I32, |a, b| {
                if b == 0 {
                    wasm_trap("divide by zero")
                }
                if a == i32::MIN && b == -1 {
                    wasm_trap("divide result unrepresentable")
                }
                a / b
            }),
            0x6e => binary!(i32, I32, |a, b| {
                if b == 0 {
                    wasm_trap("divide by zero")
                }
                ((a as u32) / (b as u32)) as i32
            }),
            0x6f => binary!(i32, I32, |a, b| {
                if b == 0 {
                    wasm_trap("remainder by zero")
                }
                a.wrapping_rem(b)
            }),
            0x70 => binary!(i32, I32, |a, b| {
                if b == 0 {
                    wasm_trap("remainder by zero")
                }
                ((a as u32) % (b as u32)) as i32
            }),
            0x71 => binary!(i32, I32, |a, b| a & b),
            0x72 => binary!(i32, I32, |a, b| a | b),
            0x73 => binary!(i32, I32, |a, b| a ^ b),
            0x74 => binary!(i32, I32, |a, b| a.wrapping_shl(b as u32)),
            0x75 => binary!(i32, I32, |a, b| a.wrapping_shr(b as u32)),
            0x76 => binary!(i32, I32, |a, b| (a as u32).wrapping_shr(b as u32) as i32),
            0x77 => binary!(i32, I32, |a, b| a.rotate_left(b as u32 % 32)),
            0x78 => binary!(i32, I32, |a, b| a.rotate_right(b as u32 % 32)),
            0x79 => unary!(i64, I64, |a| i64::from(a.leading_zeros())),
            0x7a => unary!(i64, I64, |a| i64::from(a.trailing_zeros())),
            0x7b => unary!(i64, I64, |a| i64::from(a.count_ones())),
            0x7c => binary!(i64, I64, |a, b| a.wrapping_add(b)),
            0x7d => binary!(i64, I64, |a, b| a.wrapping_sub(b)),
            0x7e => binary!(i64, I64, |a, b| a.wrapping_mul(b)),
            0x7f => binary!(i64, I64, |a, b| {
                if b == 0 {
                    wasm_trap("divide by zero")
                }
                if a == i64::MIN && b == -1 {
                    wasm_trap("divide result unrepresentable")
                }
                a / b
            }),
            0x80 => binary!(i64, I64, |a, b| {
                if b == 0 {
                    wasm_trap("divide by zero")
                }
                ((a as u64) / (b as u64)) as i64
            }),
            0x81 => binary!(i64, I64, |a, b| {
                if b == 0 {
                    wasm_trap("remainder by zero")
                }
                a.wrapping_rem(b)
            }),
            0x82 => binary!(i64, I64, |a, b| {
                if b == 0 {
                    wasm_trap("remainder by zero")
                }
                ((a as u64) % (b as u64)) as i64
            }),
            0x83 => binary!(i64, I64, |a, b| a & b),
            0x84 => binary!(i64, I64, |a, b| a | b),
            0x85 => binary!(i64, I64, |a, b| a ^ b),
            0x86 => binary!(i64, I64, |a, b| a.wrapping_shl(b as u32)),
            0x87 => binary!(i64, I64, |a, b| a.wrapping_shr(b as u32)),
            0x88 => binary!(i64, I64, |a, b| (a as u64).wrapping_shr(b as u32) as i64),
            0x89 => binary!(i64, I64, |a, b| a.rotate_left((b as u64 % 64) as u32)),
            0x8a => binary!(i64, I64, |a, b| a.rotate_right((b as u64 % 64) as u32)),
            0x8b => unary!(f32, F32, |a| a.abs()),
            0x8c => unary!(f32, F32, |a| -a),
            0x8d => unary!(f32, F32, |a| a.ceil()),
            0x8e => unary!(f32, F32, |a| a.floor()),
            0x8f => unary!(f32, F32, |a| a.trunc()),
            0x90 => unary!(f32, F32, |a| a.round_ties_even()),
            0x91 => unary!(f32, F32, |a| a.sqrt()),
            0x92 => binary!(f32, F32, |a, b| a + b),
            0x93 => binary!(f32, F32, |a, b| a - b),
            0x94 => binary!(f32, F32, |a, b| a * b),
            0x95 => binary!(f32, F32, |a, b| a / b),
            0x96 => binary!(f32, F32, |a, b| wasm_min_f32(a, b)),
            0x97 => binary!(f32, F32, |a, b| wasm_max_f32(a, b)),
            0x98 => binary!(f32, F32, |a, b| a.copysign(b)),
            0x99 => unary!(f64, F64, |a| a.abs()),
            0x9a => unary!(f64, F64, |a| -a),
            0x9b => unary!(f64, F64, |a| a.ceil()),
            0x9c => unary!(f64, F64, |a| a.floor()),
            0x9d => unary!(f64, F64, |a| a.trunc()),
            0x9e => unary!(f64, F64, |a| a.round_ties_even()),
            0x9f => unary!(f64, F64, |a| a.sqrt()),
            0xa0 => binary!(f64, F64, |a, b| a + b),
            0xa1 => binary!(f64, F64, |a, b| a - b),
            0xa2 => binary!(f64, F64, |a, b| a * b),
            0xa3 => binary!(f64, F64, |a, b| a / b),
            0xa4 => binary!(f64, F64, |a, b| wasm_min_f64(a, b)),
            0xa5 => binary!(f64, F64, |a, b| wasm_max_f64(a, b)),
            0xa6 => binary!(f64, F64, |a, b| a.copysign(b)),
            0xa7 => unary!(i64, I32, |a| a as i32),
            0xa8 => unary!(f32, I32, |a| wasm_trunc(f64::from(a), -2147483649.0, 2147483648.0) as i32),
            0xa9 => unary!(f32, I32, |a| wasm_trunc(f64::from(a), -1.0, 4294967296.0) as u32 as i32),
            0xaa => unary!(f64, I32, |a| wasm_trunc(a, -2147483649.0, 2147483648.0) as i32),
            0xab => unary!(f64, I32, |a| wasm_trunc(a, -1.0, 4294967296.0) as u32 as i32),
            0xac => unary!(i32, I64, |a| i64::from(a)),
            0xad => unary!(i32, I64, |a| i64::from(a as u32)),
            0xae => unary!(f32, I64, |a| wasm_trunc(f64::from(a), -9223373136366403584.0, 9223372036854775808.0) as i64),
            0xaf => unary!(f32, I64, |a| wasm_trunc(f64::from(a), -1.0, 18446744073709551616.0) as u64 as i64),
            0xb0 => unary!(f64, I64, |a| wasm_trunc(a, -9223372036854777856.0, 9223372036854775808.0) as i64),
            0xb1 => unary!(f64, I64, |a| wasm_trunc(a, -1.0, 18446744073709551616.0) as u64 as i64),
            0xb2 => unary!(i32, F32, |a| a as f32),
            0xb3 => unary!(i32, F32, |a| a as u32 as f32),
            0xb4 => unary!(i64, F32, |a| a as f32),
            0xb5 => unary!(i64, F32, |a| a as u64 as f32),
            0xb6 => unary!(f64, F32, |a| a as f32),
            0xb7 => unary!(i32, F64, |a| f64::from(a)),
            0xb8 => unary!(i32, F64, |a| f64::from(a as u32)),
            0xb9 => unary!(i64, F64, |a| a as f64),
            0xba => unary!(i64, F64, |a| a as u64 as f64),
            0xbb => unary!(f32, F64, |a| f64::from(a)),
            0xbc => unary!(f32, I32, |a| a.to_bits() as i32),
            0xbd => unary!(f64, I64, |a| a.to_bits() as i64),
            0xbe => unary!(i32, F32, |a| f32::from_bits(a as u32)),
            0xbf => unary!(i64, F64, |a| f64::from_bits(a as u64)),
            0xc0 => unary!(i32, I32, |a| i32::from(a as i8)),
            0xc1 => unary!(i32, I32, |a| i32::from(a as i16)),
            0xc2 => unary!(i64, I64, |a| i64::from(a as i8)),
            0xc3 => unary!(i64, I64, |a| i64::from(a as i16)),
            0xc4 => unary!(i64, I64, |a| i64::from(a as i32)),
            0xd0 => stack.push(reader.table_kind().null()),
            0xd1 => {
                let value = pop!();
                stack.push(WasmValue::I32(i32::from(matches!(value, WasmValue::FuncRef(None) | WasmValue::ExternRef(None)))));
            }
            0xd2 => stack.push(WasmValue::FuncRef(Some(reader.u32()))),
            0xfc => match reader.u32() {
                // Saturating truncation: Rust's `as` casts saturate and map
                // NaN to zero, which is exactly the wasm semantics.
                0 => unary!(f32, I32, |a| a as i32),
                1 => unary!(f32, I32, |a| a as u32 as i32),
                2 => unary!(f64, I32, |a| a as i32),
                3 => unary!(f64, I32, |a| a as u32 as i32),
                4 => unary!(f32, I64, |a| a as i64),
                5 => unary!(f32, I64, |a| a as u64 as i64),
                6 => unary!(f64, I64, |a| a as i64),
                7 => unary!(f64, I64, |a| a as u64 as i64),
                8 => {
                    let segment = reader.u32() as usize;
                    reader.byte();
                    let length = pop!().i32() as u32 as usize;
                    let source = pop!().i32() as u32 as usize;
                    let target = pop!().i32() as u32 as usize;
                    let bytes = instance.with(|data| {
                        if data.dropped.get(segment).copied().unwrap_or(true) {
                            Vec::new()
                        } else {
                            data.module.data[segment].bytes.clone()
                        }
                    });
                    let memory = memory.as_ref().unwrap_or_else(|| wasm_trap("memory access out of bounds"));
                    let mut memory = memory.borrow_mut();
                    if source + length > bytes.len() || target + length > memory.len() {
                        wasm_trap("memory access out of bounds");
                    }
                    memory[target..target + length].copy_from_slice(&bytes[source..source + length]);
                }
                9 => {
                    let segment = reader.u32() as usize;
                    instance.with_mut(|data| {
                        if let Some(dropped) = data.dropped.get_mut(segment) {
                            *dropped = true;
                        }
                    });
                }
                10 => {
                    reader.byte();
                    reader.byte();
                    let length = pop!().i32() as u32 as usize;
                    let source = pop!().i32() as u32 as usize;
                    let target = pop!().i32() as u32 as usize;
                    let memory = memory.as_ref().unwrap_or_else(|| wasm_trap("memory access out of bounds"));
                    let mut memory = memory.borrow_mut();
                    if source + length > memory.len() || target + length > memory.len() {
                        wasm_trap("memory access out of bounds");
                    }
                    memory.copy_within(source..source + length, target);
                }
                11 => {
                    reader.byte();
                    let length = pop!().i32() as u32 as usize;
                    let value = pop!().i32() as u8;
                    let target = pop!().i32() as u32 as usize;
                    let memory = memory.as_ref().unwrap_or_else(|| wasm_trap("memory access out of bounds"));
                    let mut memory = memory.borrow_mut();
                    if target + length > memory.len() {
                        wasm_trap("memory access out of bounds");
                    }
                    memory[target..target + length].fill(value);
                }
                15 => {
                    let table = reader.u32();
                    let delta = pop!().i32() as u32;
                    let value = pop!();
                    let previous = wasm_table_grow(instance, table, delta, value);
                    stack.push(WasmValue::I32(previous.map_or(-1, |n| n as i32)));
                }
                16 => stack.push(WasmValue::I32(wasm_table_size(instance, reader.u32()) as i32)),
                17 => {
                    let table = reader.u32() as usize;
                    let count = pop!().i32() as u32 as usize;
                    let value = pop!();
                    let start = pop!().i32() as u32 as usize;
                    instance.with_mut(|data| {
                        let entries = data.tables.get_mut(table)
                            .filter(|t| t.kind.accepts(&value))
                            .and_then(|t| t.entries.get_mut(start..start.saturating_add(count)))
                            .unwrap_or_else(|| wasm_trap("table index is out of bounds"));
                        entries.fill(value);
                    });
                }
                other => wasm_compile_error(&format!("unsupported instruction 0xfc {other}")),
            },
            other => wasm_compile_error(&format!("unsupported instruction 0x{other:02x}")),
        }
    }
    if stack.len() < result_count {
        wasm_trap("stack underflow");
    }
    stack.split_off(stack.len() - result_count)
}

/// Trapping float-to-integer truncation: the value must lie strictly inside
/// (low, high) after truncation toward zero.
fn wasm_trunc(value: f64, low: f64, high: f64) -> f64 {
    if value.is_nan() {
        wasm_trap("float unrepresentable in integer range");
    }
    let truncated = value.trunc();
    if truncated <= low || truncated >= high {
        wasm_trap("float unrepresentable in integer range");
    }
    truncated
}

fn wasm_min_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        return f32::NAN;
    }
    if a == b {
        return if a.is_sign_negative() { a } else { b };
    }
    a.min(b)
}

fn wasm_max_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        return f32::NAN;
    }
    if a == b {
        return if a.is_sign_positive() { a } else { b };
    }
    a.max(b)
}

fn wasm_min_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a == b {
        return if a.is_sign_negative() { a } else { b };
    }
    a.min(b)
}

fn wasm_max_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a == b {
        return if a.is_sign_positive() { a } else { b };
    }
    a.max(b)
}
