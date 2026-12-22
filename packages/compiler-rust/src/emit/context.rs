//! One immutable module owns one ordered value inventory for one emission.
use super::*;
use std::collections::HashMap;

pub(super) struct Emission<'a> {
    module: &'a Module,
    pub(super) capture_errors: bool,
    pub(super) capture_frames: bool,
    pub(super) buffer_objects: bool,
    pub(super) cached_namespaces: bool,
    pub(super) generated: generated_functions::Catalog,
    functions_by_name: HashMap<&'a str, &'a Function>,
    classes_by_name: HashMap<&'a str, &'a crate::ir::Class>,
    value_types: Vec<Type>,
    value_ids: HashMap<Type, usize>,
    function_types: Vec<Type>,
    function_ids: HashMap<Type, usize>,
    pub(super) storage: storage::Layout<'a>,
    callable_functions: std::collections::HashSet<String>,
    receiver_types: std::collections::HashSet<Type>,
    record_tags: Vec<usize>,
    direct_records: std::collections::HashSet<usize>,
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
        let mut lookup = false;
        let mut callable_functions = std::collections::HashSet::new();
        module.visit_expressions(&mut |value| {
            cached_namespaces |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "dyn.cachedNamespace");
            capture_errors |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "error.stack");
            capture_frames |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "error.captureStackTrace");
            buffer_objects |= matches!(value, Expr::Intrinsic { name, .. } if matches!(name.as_str(), "global.bufferConstructor" | "global.bufferModule" | "global.object"));
            lookup |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "function.precompiled");
            if let Expr::Closure { fn_name, .. } = value {
                callable_functions.insert(fn_name.clone());
            }
        });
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
            generated: if lookup {
                generated_functions::collect(module)
            } else {
                Default::default()
            },
            functions_by_name: module
                .functions
                .iter()
                .map(|f| (f.name.as_str(), f))
                .collect(),
            classes_by_name: module
                .classes
                .iter()
                .map(|c| (c.name.as_str(), c))
                .collect(),
            value_types,
            value_ids,
            function_types,
            function_ids,
            storage: storage::Layout::new(module),
            callable_functions,
            receiver_types,
            record_tags,
            direct_records,
        }
    }

    /// Fingerprint what a function body can observe about other functions
    /// and shared storage. Include the emitted preamble (including frames
    /// and entry initializers) before adapter pruning. When adding a new
    /// cross-function optimization, include its dependencies here too.
    pub(super) fn body_abi(&self, prefix: &str) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(blake3::hash(prefix.as_bytes()).as_bytes());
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
                    &function.return_type,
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
        self.functions_by_name.get(name).copied()
    }

    pub(super) fn class(&self, name: &str) -> Option<&'a crate::ir::Class> {
        self.classes_by_name.get(name).copied()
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
