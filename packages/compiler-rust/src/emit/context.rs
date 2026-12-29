//! One immutable module owns one ordered value inventory for one emission.
use super::*;
use std::collections::HashMap;

/// A source file with the offset of each line.
pub(super) struct SourceText {
    pub(super) text: String,
    lines: Vec<usize>,
}

impl SourceText {
    /// The line and the UTF-16 column of an offset, both from 1.
    pub(super) fn position(&self, offset: usize) -> (usize, usize) {
        let line = self.lines.partition_point(|start| *start <= offset);
        let start = self.lines[line - 1];
        (line, self.text[start..offset].encode_utf16().count() + 1)
    }
}

pub(super) struct Emission<'a> {
    module: &'a Module,
    pub(super) capture_errors: bool,
    pub(super) capture_frames: bool,
    pub(super) buffer_objects: bool,
    pub(super) cached_namespaces: bool,
    /// The process object is reachable as a value, so listeners can be
    /// registered on it at run time.
    pub(super) process_value: bool,
    pub(super) module_values: bool,
    /// Builtin modules whose object or constants the program reads.
    pub(super) node_modules: std::collections::BTreeSet<String>,
    pub(super) generated: generated_functions::Catalog,
    sources: std::cell::RefCell<HashMap<String, Option<std::rc::Rc<SourceText>>>>,
    pub(super) function_source_range: std::cell::OnceCell<std::ops::Range<usize>>,
    functions_by_name: HashMap<&'a str, usize>,
    classes_by_name: HashMap<&'a str, usize>,
    captures: std::sync::OnceLock<(Vec<String>, HashMap<String, usize>)>,
    value_types: Vec<Type>,
    value_ids: HashMap<Type, usize>,
    function_types: Vec<Type>,
    function_ids: HashMap<Type, usize>,
    pub(super) storage: storage::Layout<'a>,
    callable_functions: std::collections::HashSet<String>,
    receiver_types: std::collections::HashSet<Type>,
    record_tags: Vec<usize>,
    direct_records: std::collections::HashSet<usize>,
    /// Classes whose own constructor sets the prototype of `this` to the
    /// class's prototype.
    pub(super) prototype_repairs: std::collections::BTreeSet<usize>,
}

impl<'a> Emission<'a> {
    pub(super) fn new(module: &'a Module) -> Self {
        let tracing = std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|value| value == "1");
        let mut stamp = std::time::Instant::now();
        let mut mark = |name: &str| {
            if tracing {
                eprintln!(
                    "js-rust: emission inventory {name} ({} ms)",
                    stamp.elapsed().as_millis()
                );
            }
            stamp = std::time::Instant::now();
        };
        let mut capture_errors = false;
        let mut capture_frames = false;
        let mut buffer_objects = false;
        let mut cached_namespaces = false;
        let process_value = values::uses_process_value(module);
        let module_values = values::uses_module_values(module);
        let mut node_modules = std::collections::BTreeSet::new();
        let mut lookup = false;
        let mut callable_functions = std::collections::HashSet::new();
        module.visit_expressions(&mut |value| {
            cached_namespaces |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "dyn.cachedNamespace");
            if let Expr::LibCall { r#fn, args, .. } = value
                && matches!(r#fn.as_str(), "dyn.cachedNamespace" | "dyn.moduleConstant")
                && let Some(Expr::StrLit { value: name, .. }) = args.first()
            {
                node_modules.insert(name.clone());
            }
            capture_errors |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "error.stack");
            capture_frames |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "error.captureStackTrace");
            buffer_objects |= matches!(value, Expr::Intrinsic { name, .. } if matches!(name.as_str(), "global.bufferConstructor" | "global.bufferModule" | "global.object"));
            lookup |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "function.precompiled");
            if let Expr::Closure { fn_name, .. } = value {
                callable_functions.insert(fn_name.clone());
            }
        });
        let constructors = module
            .functions
            .iter()
            .filter(|function| function.name.ends_with(".constructor"))
            .map(|function| (function.name.as_str(), function))
            .collect::<HashMap<_, _>>();
        let mut prototype_repairs = std::collections::BTreeSet::new();
        for (index, class) in module.classes.iter().enumerate() {
            let constructor = format!("%{}.constructor", class.name);
            if constructors.get(constructor.as_str()).is_some_and(|function| {
                let mut repairs = false;
                function.visit_expressions(&mut |value| {
                    repairs |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "class.repairPrototype");
                });
                repairs
            }) {
                prototype_repairs.insert(index);
            }
        }
        callable_functions.extend(
            module
                .classes
                .iter()
                .flat_map(|class| &class.symbol_methods)
                .filter_map(|method| method.function.clone()),
        );
        mark("callable functions");
        let value_types = values::collect_types(module, &callable_functions);
        mark("value types");
        let value_ids = value_types
            .iter()
            .cloned()
            .enumerate()
            .map(|(id, ty)| (ty, id))
            .collect();
        mark("value ids");
        let function_types = functions::collect_types(module, &callable_functions);
        mark("function types");
        let function_ids = function_types
            .iter()
            .cloned()
            .enumerate()
            .map(|(id, ty)| (ty, id))
            .collect();
        mark("function ids");
        let receiver_types = crate::ir::receiver_aware_function_types(&module.functions);
        mark("receiver types");
        let record_tags =
            crate::ir::record_equivalence::record_representatives(&module.records, &module.unions);
        mark("record tags");
        let direct_records = record_storage::direct_records(module);
        mark("record storage");
        Self {
            module,
            capture_errors: capture_errors || capture_frames,
            capture_frames,
            buffer_objects,
            cached_namespaces,
            process_value,
            module_values,
            node_modules,
            generated: if lookup {
                generated_functions::collect(module)
            } else {
                Default::default()
            },
            sources: Default::default(),
            function_source_range: Default::default(),
            functions_by_name: module
                .functions
                .iter()
                .enumerate()
                .map(|(index, function)| (function.name.as_str(), index))
                .collect(),
            classes_by_name: module
                .classes
                .iter()
                .enumerate()
                .map(|(index, class)| (class.name.as_str(), index))
                .collect(),
            captures: std::sync::OnceLock::new(),
            value_types,
            value_ids,
            function_types,
            function_ids,
            storage: storage::Layout::new(module),
            callable_functions,
            receiver_types,
            record_tags,
            direct_records,
            prototype_repairs,
        }
    }

    /// Fingerprint what a function body can observe about other functions
    /// and shared storage. Include the emitted preamble (including frames
    /// and entry initializers) before adapter pruning. When adding a new
    /// cross-function optimization, include its dependencies here too.
    pub(super) fn body_abi(&self, prefix: &str) -> String {
        let mut hash = blake3::Hasher::new();
        // Function.prototype.toString reads the freshly emitted table by
        // index. Bodies do not embed its text or byte offsets.
        let text = self
            .function_source_range
            .get()
            .cloned()
            .unwrap_or_default();
        let mut preamble = blake3::Hasher::new();
        preamble.update(&prefix.as_bytes()[..text.start]);
        preamble.update(&prefix.as_bytes()[text.end..]);
        hash.update(preamble.finalize().as_bytes());
        serde_json::to_writer(
            &mut hash,
            &(
                &self.entry,
                &self.source_file,
                &self.records,
                &self.unions,
                &self.classes,
                &self.globals,
                &self.value_types,
                &self.function_types,
                &self.record_tags,
                self.capture_errors,
                self.capture_frames,
                self.generated.is_empty(),
            ),
        )
        .expect("native body ABI");
        for id in 0..self.records.len() {
            hash.update(&[u8::from(self.direct_records.contains(&id))]);
        }
        for ty in &self.function_types {
            hash.update(&[u8::from(self.receiver_types.contains(ty))]);
        }
        for function in &self.functions {
            serde_json::to_writer(
                &mut hash,
                &(
                    &function.name,
                    function.is_async,
                    &function.generator,
                    function.rest,
                    &function.params,
                    &function.captures,
                    (&function.return_type, &function.adopts),
                    function.reads_receiver(),
                    self.callable_function(&function.name),
                ),
            )
            .expect("native function signature");
            for p in &function.params {
                hash.update(&[u8::from(classes::lazy_constructor_capture(
                    function,
                    &p.local_id,
                    self,
                ))]);
            }
        }
        hash.finalize().to_hex().to_string()
    }

    pub(super) fn named_function(&self, name: &str) -> Option<&'a Function> {
        let index = *self.functions_by_name.get(name)?;
        Some(&self.module.functions[index])
    }

    pub(super) fn class(&self, name: &str) -> Option<&'a crate::ir::Class> {
        let index = *self.classes_by_name.get(name)?;
        Some(&self.module.classes[index])
    }

    pub(super) fn source_text(&self, file: &str) -> Option<std::rc::Rc<SourceText>> {
        if let Some(source) = self.sources.borrow().get(file) {
            return source.clone();
        }
        let source = crate::incremental::inputs::read_to_string(file)
            .ok()
            .map(|text| {
                let ends = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n');
                let lines = std::iter::once(0)
                    .chain(ends.map(|(at, _)| at + 1))
                    .collect();
                std::rc::Rc::new(SourceText { text, lines })
            });
        self.sources
            .borrow_mut()
            .insert(file.to_string(), source.clone());
        source
    }

    pub(super) fn function_index(&self, name: &str) -> usize {
        *self
            .functions_by_name
            .get(name)
            .expect("validated function name")
    }

    pub(super) fn class_index(&self, name: &str) -> usize {
        *self
            .classes_by_name
            .get(name)
            .expect("validated class name")
    }

    fn captures(&self) -> &(Vec<String>, HashMap<String, usize>) {
        self.captures.get_or_init(|| {
            let types = functions::capture_types(self);
            let ids = types
                .iter()
                .cloned()
                .enumerate()
                .map(|(id, ty)| (ty, id))
                .collect();
            (types, ids)
        })
    }

    /// The Rust types closures capture. Their position names the variant that
    /// stores one and the function that reads it.
    pub(super) fn capture_types(&self) -> &[String] {
        &self.captures().0
    }

    pub(super) fn capture_id(&self, ty: &str) -> usize {
        self.captures().1[ty]
    }

    pub(super) fn method(&self, class: &str, name: &str) -> Option<&'a Function> {
        self.module.resolve_method(
            class,
            name,
            |key| self.class(key),
            |key| self.named_function(key),
        )
    }

    pub(super) fn value_types(&self) -> &[Type] {
        &self.value_types
    }

    pub(super) fn function_types(&self) -> &[Type] {
        &self.function_types
    }
    pub(super) fn function_reads_receiver(&self, ty: &Type) -> bool {
        self.receiver_types.contains(ty)
    }

    pub(super) fn function_type_id(&self, ty: &Type) -> usize {
        *self
            .function_ids
            .get(ty)
            .expect("inventoried native function signature")
    }

    pub(super) fn callable_function(&self, name: &str) -> bool {
        self.callable_functions.contains(name)
    }

    pub(super) fn callable_function_count(&self) -> usize {
        self.callable_functions.len()
    }

    pub(super) fn value_type_id(&self, ty: &Type) -> usize {
        *self
            .value_ids
            .get(ty)
            .unwrap_or_else(|| panic!("inventoried native value ABI: {ty:?}"))
    }

    pub(super) fn record_tag(&self, shape_id: usize) -> usize {
        self.record_tags[shape_id]
    }

    pub(super) fn record_is_shared(&self, shape_id: usize) -> bool {
        !self.direct_records.contains(&shape_id)
    }
}

impl std::ops::Deref for Emission<'_> {
    type Target = Module;

    fn deref(&self) -> &Self::Target {
        self.module
    }
}
