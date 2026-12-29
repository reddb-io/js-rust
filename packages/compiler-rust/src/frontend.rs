//! Checked source adaptation and lowering into js-rust-owned types and IR.
use crate::{
    builtins,
    ir::{self, Expr, Function, Loc, Local, Module, Param, Stmt, Type},
};
use source_frontend::{
    checker::Checker,
    flags::{ModifierFlags, NodeFlags, SymbolFlags, TypeFlags},
    prelude::{
        Node, SyntaxKind, TypeId, get_source_file_of_node, get_token_pos_of_node, source_file_info,
        source_file_text,
    },
    program,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
mod aggregates;
mod array_methods;
mod array_search;
mod arrays;
mod assertions;
mod assets;
mod async_context;
mod bigint;
mod bindings;
mod buffers;
mod bun;
mod bun_ffi;
mod callables;
mod callbacks;
mod child_process;
mod classes;
mod codecs;
mod collections;
pub(crate) mod commonjs;
mod comparisons;
mod conditional_facts;
mod console;
mod container_abi;
mod contextual_record_storage;
mod crypto;
mod data_tables;
mod declaration_abi;
mod declarations;
mod deletion;
mod destructuring;
mod directories;
mod dirents;
mod enums;
mod erased_operations;
mod exceptions;
mod filesystem;
mod filesystem_glob;
mod filesystem_reads;
mod filesystem_writes;
mod for_of;
mod function_completion;
mod function_profiles;
mod function_properties;
mod function_reflection;
mod functions;
mod generators;
mod generic_specialization;
mod helpers;
mod hoisted_reads;
pub mod inspect;
mod inspector_session;
mod intl;
mod json_functions;
mod json_modules;
mod local_storage;
mod logical;
mod loops;
mod missing_reads;
mod module_graph;
mod module_metadata;
mod module_values;
pub(crate) mod modules;
mod namespace_values;
mod native_fetch;
mod native_net;
mod native_url;
mod number_constructor;
mod number_parsers;
mod number_predicates;
mod numeric_binary;
mod object_methods;
mod object_presence;
mod optional_access;
mod parameter_abi;
mod parameter_defaults;
pub(crate) mod parameter_imports;
mod parameter_patterns;
mod parameters;
mod pipeline;
mod primitives;
mod process;
mod promises;
mod property_access;
mod property_keys;
mod proxy;
mod reassigned_types;
mod receivers;
mod record_construction;
mod recursive_closures;
mod reflection;
mod regex;
mod regex_captures;
mod replaced_members;
pub(crate) mod rewrite;
mod runtime_types;
mod sequence_bindings;
mod sets;
mod sqlite;
mod standard_functions;
mod standard_objects;
mod static_eval;
mod stats;
mod storage;
mod string_construction;
mod string_decoder;
mod string_index;
mod strings;
mod switch;
mod symbols;
mod syntax_index;
mod timers;
mod tuples;
mod type_graph;
mod typed_arrays;
mod types;
mod union_literals;
mod union_spreads;
mod updates;
mod values;
mod vars;
mod weak_maps;
mod weak_references;
mod zlib;

pub const REVISION: &str = "780dc512d64f40afebffa6a7028207649fb7ed1c";

pub(crate) fn path_for_frontend(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!("//{}", unc.replace('\\', "/"))
    } else {
        text.strip_prefix(r"\\?\")
            .unwrap_or(&text)
            .replace('\\', "/")
    }
}

#[cfg(test)]
pub use pipeline::lower;
pub use pipeline::{DiagnosticOptions, diagnose, lower_with_profile};

fn needs_execution_view() -> bool {
    fn has_literal_require(node: Node) -> bool {
        if node.kind() == SyntaxKind::CallExpression
            && node.expression().kind() == SyntaxKind::Identifier
            && node.expression().text() == "require"
        {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if matches!(arguments.as_slice(), [specifier] if specifier.kind() == SyntaxKind::StringLiteral)
            {
                return true;
            }
        }
        let mut found = false;
        node.for_each_child(&mut |child| {
            found = has_literal_require(child);
            found
        });
        found
    }
    program::source_files().into_iter().any(|file| {
        if is_declaration(&source_file_info(file).file_name) {
            return false;
        }
        if crate::project::contains_jsx(file) {
            return true;
        }
        if has_literal_require(file) {
            return true;
        }
        // A dynamic-only entry can resolve against a declaration contract in
        // the checked program. Its executable package body is loaded by the
        // execution view just like a static import.
        if !modules::dynamic_imports(file).is_empty()
            || !parameter_imports::parameter_imports(file).is_empty()
        {
            return true;
        }
        program::with_type_checker_for_file(file, move |checker| {
            file.statements().into_iter().any(|node| {
                let Some(specifier) = modules::runtime_specifier(node) else {
                    return false;
                };
                if builtins::module(specifier.text()).is_some() {
                    return false;
                }
                let symbol = checker.get_symbol_at_location(specifier, false);
                if symbol.0 == 0 {
                    return false;
                }
                let target = checker.sym(symbol).value_declaration;
                !target.is_nil()
                    && target.kind() == SyntaxKind::SourceFile
                    && is_declaration(&source_file_info(target).file_name)
            })
        })
    })
}

fn is_declaration(path: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
}

fn refusal(file: &str, node: Node, detail: &str) -> String {
    if node.is_nil() {
        return format!(
            "JSRN1001: {file}:0..0: {detail} (synthetic node); native subset only, no fallback"
        );
    }
    format!(
        "JSRN1001: {file}:{}..{}: {detail}; native subset only, no fallback",
        node.pos(),
        node.end()
    )
}

#[derive(Clone)]
struct Signature {
    is_async: bool,
    generator: Option<ir::GeneratorChannels>,
    rest: bool,
    node: Node,
    file: String,
    name: String,
    params: Vec<Param>,
    return_type: Type,
}

type HelperNames = HashMap<(String, Vec<Type>, Type), String>;

struct Lowerer<'a> {
    diagnostic_errors: Option<Vec<String>>,
    profile_dispatchers: HashMap<usize, u32>,
    checker: &'a mut Checker,
    console_prelude: Option<String>,
    console_global: Option<(ir::Global, Expr)>,
    entry_file: String,
    file: String,
    locals: Vec<Local>,
    bindings: Snapshot<HashMap<u32, Local>>,
    // Planning populates these tables before speculative expression
    // lowering. A checkpoint only needs a copy when a table changes.
    module_bindings: std::sync::Arc<HashMap<u32, Local>>,
    default_exports: std::sync::Arc<HashMap<declarations::Key, Local>>,
    default_aliases: Snapshot<HashMap<u32, u32>>,
    unobserved_default_exports: Snapshot<HashSet<declarations::Key>>,
    globals: Snapshot<Vec<ir::Global>>,
    functions: Snapshot<functions::FunctionGraph>,
    return_type: Option<Type>,
    is_async_function: bool,
    generator: Option<ir::GeneratorChannels>,
    native_functions: Snapshot<HashMap<u32, (&'static str, String)>>,
    native_namespaces: Snapshot<HashMap<u32, &'static str>>,
    native_require_calls: Snapshot<HashMap<declarations::Key, &'static str>>,
    native_local_symbols: Snapshot<HashSet<u32>>,
    native_dynamic_values: Snapshot<HashSet<u32>>,
    ambiguous_native_targets: Snapshot<HashSet<u32>>,
    json_imports: Snapshot<HashSet<u32>>,
    records: Snapshot<Vec<ir::Record>>,
    unions: Snapshot<Vec<ir::Union>>,
    types: Snapshot<type_graph::TypeCache>,
    type_stack: Vec<TypeId>,
    outer: Vec<Snapshot<HashMap<u32, Local>>>,
    captures: Vec<(u32, Param)>,
    recursive_functions: Snapshot<HashMap<u32, Type>>,
    hoisted_function_initializers: Snapshot<HashSet<u32>>,
    caught_aliases: HashMap<u32, Local>,
    lifted: Snapshot<LiftedFunctions>,
    next_closure: usize,
    helpers: Snapshot<HelperNames>,
    /// Helpers behind `new value(...)`: their argument count, or `None` when
    /// the arguments arrive as one list.
    dynamic_constructors: Snapshot<Vec<(String, Option<usize>, Node)>>,
    /// Module globals already published by a module-level binding (a second
    /// CommonJS destructure of the same export re-assigns instead).
    published_module_globals: Snapshot<HashSet<String>>,
    /// Module globals published by more than one module (initialized to
    /// undefined at program start; every publisher re-assigns).
    shared_module_globals: Snapshot<HashSet<String>>,
    /// Private-slot WeakMap globals of class expressions, initialized in the
    /// entry prelude because the expression itself is not a top-level statement.
    deferred_private_slots: Snapshot<Vec<(String, Type)>>,
    /// JavaScript object-pattern parameters whose JSDoc record is contradicted
    /// by a direct caller (a null in a non-null field); they own a Dyn slot.
    js_dynamic_patterns: Snapshot<HashSet<Node>>,
    /// Functions given to a call that invokes them with values of its own.
    js_callbacks: Snapshot<HashSet<u32>>,
    /// JavaScript overrides with fixed parameters whose base method takes a
    /// rest array: they share the base's rest ABI and unpack their parameters.
    js_unpacked_rest_methods: Snapshot<HashSet<Node>>,
    /// Whether a better-sqlite3 Database constructor value was lowered.
    better_sqlite_used: bool,
    /// Reads of unported members of a constant builtin import namespace
    /// (`streamModule.Readable`), each lowered to an explicit JSR1031 throw.
    unported_namespace_members: Snapshot<HashMap<Node, String>>,
    /// JavaScript operations the typed lowering refused, and whether the
    /// erased operands can perform them. Speculative lowering shares it.
    erased_operations: std::rc::Rc<std::cell::RefCell<HashMap<Node, bool>>>,
    declarations: std::sync::Arc<HashMap<declarations::Key, declarations::Hint>>,
    declaration_abi: bool,
    projections: std::sync::Arc<HashMap<declarations::Key, Type>>,
    literal_choices: Snapshot<HashMap<declarations::Key, Type>>,
    contextual_record_storage: Snapshot<HashMap<u32, Type>>,
    planned_local_storage: Snapshot<HashMap<u32, Type>>,
    /// JavaScript flag parameters: reads keep the caller's own value.
    flag_parameters: Snapshot<HashSet<u32>>,
    /// JavaScript variables whose checker type stays Set or Map after they
    /// were rebound to something else.
    rebound_collections: Snapshot<HashSet<u32>>,
    /// Bindings that hold the instance a byte subclass `subarray` created.
    byte_species_bindings: Snapshot<HashSet<u32>>,
    /// The captures the current class member reads through its class: capture
    /// slot, owning class, type and whether the binding can change, by symbol.
    member_captures: HashMap<u32, (usize, String, Type, bool)>,
    origins: Snapshot<classes::origins::Origins>,
    classes: Snapshot<classes::ClassGraph>,
    instance_this: Option<Local>,
    module_vars: Snapshot<HashMap<u32, Type>>,
    // Value contracts for undefined-capable var/parameter/deferred let cells.
    var_types: Snapshot<HashMap<u32, Type>>,
    var_defined: Snapshot<HashSet<u32>>,
    nested_assignment_symbols: Snapshot<HashSet<u32>>,
    js_absence_parameters: Snapshot<HashSet<u32>>,
    js_null_parameters: Snapshot<HashSet<u32>>,
    // Concrete slots proven from every direct use of a private JavaScript
    // function. Public/escaping functions retain their declaration ABI.
    js_parameter_types: Snapshot<HashMap<u32, Type>>,
    absence_returns: Snapshot<HashSet<u32>>,
    absence_assignments: Snapshot<HashSet<u32>>,
    js_absent_fields: Snapshot<HashSet<(TypeId, String)>>,
    js_array_record_seeds: Snapshot<HashMap<u32, TypeId>>,
    enums: Snapshot<enums::EnumGraph>,
    callables: Snapshot<HashMap<usize, Type>>,
    polymorphic_callables: Snapshot<HashMap<u32, usize>>,
    data_bindings: Snapshot<HashSet<u32>>,
    data_types: Snapshot<HashSet<TypeId>>,
    function_names: Snapshot<std::collections::BTreeMap<String, ir::FunctionMetadata>>,
    nominal_return_functions: Snapshot<HashSet<u32>>,
    /// `call_target` results per call expression: they depend only on the
    /// AST and the checker, and parameter planning resolves every call on
    /// each fixpoint round (raffel's CLI spent minutes re-resolving them).
    call_target_cache: Snapshot<HashMap<Node, u32>>,
    call_target_caching: bool,
    syntax: syntax_index::SyntaxIndex,
    /// JavaScript declarations whose later values contradict their type.
    reassigned: std::rc::Rc<reassigned_types::Reassigned>,
    replaced: std::rc::Rc<replaced_members::ReplacedMembers>,
    file_symbols: syntax_index::FileSymbols,
    /// Generic type parameters the whole program instantiates one way.
    generic_specializations: Snapshot<HashMap<TypeId, TypeId>>,
    commonjs: Snapshot<commonjs::Graph>,
    namespace_values: Snapshot<namespace_values::NamespaceValues>,
    // Runtime source path -> checked declaration path. A declaration module
    // and its JavaScript implementation use one namespace capsule ABI while
    // retaining distinct module slots and object identities.
    namespace_aliases: std::sync::Arc<HashMap<String, String>>,
    receiver_calls: Snapshot<Vec<receivers::PendingCall>>,
    asset_initializers: Snapshot<Vec<Stmt>>,
    lazy_modules: std::sync::Arc<HashMap<String, String>>,
    missing_dynamic_imports: Snapshot<HashSet<declarations::Key>>,
    unported_lazy_imports: Snapshot<HashSet<declarations::Key>>,
}

/// Diagnostic forks and layout checkpoints run on the checker's thread.
/// Share unchanged tables and detach each table on its first mutable borrow.
#[derive(Clone, Default)]
struct Snapshot<T>(std::rc::Rc<T>);

impl<T> From<T> for Snapshot<T> {
    fn from(table: T) -> Self {
        Self(std::rc::Rc::new(table))
    }
}

impl<T: FromIterator<A>, A> FromIterator<A> for Snapshot<T> {
    fn from_iter<I: IntoIterator<Item = A>>(values: I) -> Self {
        T::from_iter(values).into()
    }
}

impl<T> std::ops::Deref for Snapshot<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Snapshot<T> {
    fn deref_mut(&mut self) -> &mut T {
        std::rc::Rc::make_mut(&mut self.0)
    }
}

impl<T: Clone> Snapshot<T> {
    fn into_inner(self) -> T {
        std::rc::Rc::unwrap_or_clone(self.0)
    }
}

/// Lifted closure bodies are append-only during lowering. Share each body so
/// speculative diagnostic forks copy pointers instead of whole functions.
#[derive(Clone, Default)]
struct LiftedFunctions(Vec<std::sync::Arc<Function>>);

impl LiftedFunctions {
    fn push(&mut self, function: Function) {
        self.0.push(std::sync::Arc::new(function));
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut Function> {
        self.0
            .iter_mut()
            .find(|function| function.name == name)
            .map(std::sync::Arc::make_mut)
    }

    fn take(&mut self) -> Vec<Function> {
        std::mem::take(&mut self.0)
            .into_iter()
            .map(std::sync::Arc::unwrap_or_clone)
            .collect()
    }
}

impl<'a> Lowerer<'a> {
    // Diagnostic probes share the checker, but every mutable lowering graph is
    // copied so a failed probe cannot contaminate another one or a real build.
    fn diagnostic_fork(&mut self) -> Lowerer<'_> {
        macro_rules! fork {
            ($($field:ident),* $(,)?) => {
                Lowerer { checker: &mut *self.checker, $($field: self.$field.clone()),* }
            };
        }
        fork!(
            diagnostic_errors,
            profile_dispatchers,
            console_prelude,
            console_global,
            entry_file,
            file,
            locals,
            bindings,
            module_bindings,
            default_exports,
            default_aliases,
            unobserved_default_exports,
            globals,
            functions,
            return_type,
            is_async_function,
            generator,
            native_functions,
            native_namespaces,
            native_require_calls,
            native_local_symbols,
            native_dynamic_values,
            ambiguous_native_targets,
            json_imports,
            records,
            unions,
            types,
            type_stack,
            outer,
            captures,
            recursive_functions,
            hoisted_function_initializers,
            caught_aliases,
            lifted,
            next_closure,
            helpers,
            dynamic_constructors,
            published_module_globals,
            shared_module_globals,
            deferred_private_slots,
            js_dynamic_patterns,
            js_callbacks,
            js_unpacked_rest_methods,
            better_sqlite_used,
            unported_namespace_members,
            erased_operations,
            declarations,
            declaration_abi,
            projections,
            literal_choices,
            contextual_record_storage,
            planned_local_storage,
            flag_parameters,
            rebound_collections,
            byte_species_bindings,
            member_captures,
            origins,
            classes,
            instance_this,
            module_vars,
            var_types,
            var_defined,
            nested_assignment_symbols,
            js_absence_parameters,
            js_null_parameters,
            js_parameter_types,
            absence_returns,
            absence_assignments,
            js_absent_fields,
            js_array_record_seeds,
            enums,
            callables,
            polymorphic_callables,
            data_bindings,
            data_types,
            function_names,
            nominal_return_functions,
            call_target_cache,
            call_target_caching,
            syntax,
            file_symbols,
            reassigned,
            replaced,
            generic_specializations,
            commonjs,
            namespace_values,
            namespace_aliases,
            receiver_calls,
            asset_initializers,
            lazy_modules,
            missing_dynamic_imports,
            unported_lazy_imports,
        )
    }

    // Checkpoints own only lowering state; the checker is shared and no
    // diagnostic recovery state can be published as executable IR.
    fn diagnostic_checkpoint(&self) -> impl FnOnce(&mut Self) + use<'a> {
        macro_rules! checkpoint {
            ($($field:ident),* $(,)?) => {{
                $(let $field = self.$field.clone();)*
                move |target: &mut Self| { $(target.$field = $field;)* }
            }};
        }
        checkpoint!(
            console_prelude,
            console_global,
            entry_file,
            file,
            locals,
            bindings,
            module_bindings,
            default_exports,
            default_aliases,
            unobserved_default_exports,
            globals,
            functions,
            return_type,
            is_async_function,
            generator,
            native_functions,
            native_namespaces,
            native_require_calls,
            native_local_symbols,
            native_dynamic_values,
            ambiguous_native_targets,
            json_imports,
            records,
            unions,
            types,
            type_stack,
            outer,
            captures,
            recursive_functions,
            hoisted_function_initializers,
            caught_aliases,
            lifted,
            next_closure,
            helpers,
            dynamic_constructors,
            published_module_globals,
            shared_module_globals,
            deferred_private_slots,
            js_dynamic_patterns,
            js_callbacks,
            js_unpacked_rest_methods,
            better_sqlite_used,
            unported_namespace_members,
            declarations,
            declaration_abi,
            projections,
            literal_choices,
            contextual_record_storage,
            planned_local_storage,
            flag_parameters,
            rebound_collections,
            byte_species_bindings,
            member_captures,
            origins,
            classes,
            instance_this,
            module_vars,
            var_types,
            var_defined,
            nested_assignment_symbols,
            js_absence_parameters,
            js_null_parameters,
            js_parameter_types,
            absence_returns,
            absence_assignments,
            js_absent_fields,
            js_array_record_seeds,
            enums,
            callables,
            polymorphic_callables,
            data_bindings,
            data_types,
            commonjs,
            namespace_values,
            namespace_aliases,
            receiver_calls,
            asset_initializers,
            lazy_modules,
            missing_dynamic_imports,
            unported_lazy_imports,
        )
    }

    /// A checkpoint for lowering one expression again after it was refused. It
    /// restores what the enclosing function knows about its bindings. The
    /// program-wide tables only grow, and the second attempt uses what the
    /// first one added, so they stay: a copy per closure costs too much.
    fn scope_checkpoint(&self) -> impl FnOnce(&mut Self) + use<'a> {
        macro_rules! checkpoint {
            ($($field:ident),* $(,)?) => {{
                $(let $field = self.$field.clone();)*
                let (locals, captures) = (self.locals.len(), self.captures.len());
                move |target: &mut Self| {
                    $(target.$field = $field;)*
                    target.locals.truncate(locals);
                    target.captures.truncate(captures);
                }
            }};
        }
        checkpoint!(
            file,
            bindings,
            return_type,
            is_async_function,
            generator,
            type_stack,
            outer,
            caught_aliases,
            js_dynamic_patterns,
            declaration_abi,
            literal_choices,
            contextual_record_storage,
            planned_local_storage,
            flag_parameters,
            rebound_collections,
            member_captures,
            instance_this,
            var_types,
            var_defined,
        )
    }

    fn new(checker: &'a mut Checker, file: String, console_prelude: Option<String>) -> Self {
        Self {
            diagnostic_errors: None,
            profile_dispatchers: HashMap::new(),
            checker,
            console_prelude,
            console_global: None,
            entry_file: file.clone(),
            file,
            locals: Vec::new(),
            bindings: Default::default(),
            module_bindings: Default::default(),
            default_exports: Default::default(),
            default_aliases: Default::default(),
            unobserved_default_exports: Default::default(),
            globals: Snapshot::default(),
            functions: Snapshot::default(),
            return_type: None,
            is_async_function: false,
            generator: None,
            native_functions: Default::default(),
            native_namespaces: Default::default(),
            native_require_calls: Default::default(),
            native_local_symbols: Default::default(),
            native_dynamic_values: Default::default(),
            ambiguous_native_targets: Default::default(),
            json_imports: Default::default(),
            records: Snapshot::default(),
            unions: Snapshot::default(),
            types: Snapshot::default(),
            type_stack: Vec::new(),
            outer: Vec::new(),
            captures: Vec::new(),
            recursive_functions: Default::default(),
            hoisted_function_initializers: Default::default(),
            caught_aliases: HashMap::new(),
            lifted: Default::default(),
            next_closure: 0,
            helpers: Snapshot::default(),
            dynamic_constructors: Default::default(),
            published_module_globals: Default::default(),
            shared_module_globals: Default::default(),
            deferred_private_slots: Default::default(),
            js_dynamic_patterns: Default::default(),
            js_callbacks: Default::default(),
            js_unpacked_rest_methods: Default::default(),
            better_sqlite_used: false,
            unported_namespace_members: Default::default(),
            erased_operations: Default::default(),
            declarations: Default::default(),
            declaration_abi: false,
            projections: Default::default(),
            literal_choices: Default::default(),
            contextual_record_storage: Snapshot::default(),
            planned_local_storage: Snapshot::default(),
            flag_parameters: Default::default(),
            rebound_collections: Default::default(),
            byte_species_bindings: Default::default(),
            member_captures: HashMap::new(),
            origins: Default::default(),
            classes: Snapshot::default(),
            instance_this: None,
            module_vars: Default::default(),
            var_types: Default::default(),
            var_defined: Default::default(),
            nested_assignment_symbols: Snapshot::default(),
            js_absence_parameters: Snapshot::default(),
            js_null_parameters: Snapshot::default(),
            js_parameter_types: Snapshot::default(),
            absence_returns: Snapshot::default(),
            absence_assignments: Snapshot::default(),
            js_absent_fields: Snapshot::default(),
            js_array_record_seeds: Snapshot::default(),
            enums: Default::default(),
            callables: Default::default(),
            polymorphic_callables: Default::default(),
            data_bindings: Default::default(),
            data_types: Default::default(),
            function_names: Default::default(),
            nominal_return_functions: Default::default(),
            call_target_cache: Default::default(),
            call_target_caching: false,
            syntax: Default::default(),
            reassigned: Default::default(),
            replaced: Default::default(),
            file_symbols: Default::default(),
            generic_specializations: Default::default(),
            commonjs: Snapshot::default(),
            namespace_values: Snapshot::default(),
            namespace_aliases: Default::default(),
            receiver_calls: Default::default(),
            asset_initializers: Default::default(),
            lazy_modules: Default::default(),
            missing_dynamic_imports: Default::default(),
            unported_lazy_imports: Default::default(),
        }
    }
    /// An unported native call shape: evaluate the arguments in order, then
    /// throw JSR1031 "js-rust: <label> is not ported" when the call runs.
    fn unported_call_when_run(&mut self, node: Node, label: &str) -> Result<Expr, String> {
        let loc = self.loc(node);
        let mut stmts = Vec::new();
        for argument in node.arguments() {
            let value = if argument.kind() == SyntaxKind::SpreadElement {
                self.expression(argument.expression())?
            } else {
                self.expression(argument)?
            };
            stmts.push(Stmt::Expression {
                expr: value,
                loc: loc.clone(),
            });
        }
        Ok(Expr::Sequence {
            stmts,
            result: Box::new(Expr::LibCall {
                r#fn: "dyn.unportedConstruct".into(),
                args: vec![Expr::DynFrom {
                    value: Box::new(Expr::StrLit {
                        value: label.to_string(),
                        r#type: Type::String,
                        loc: loc.clone(),
                    }),
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }],
                r#type: Type::Dyn,
                loc: loc.clone(),
            }),
            r#type: Type::Dyn,
            loc,
        })
    }

    fn bind_native_namespace(&mut self, node: Node, module: &'static str) {
        let local = self.checker.get_symbol_at_location(node, false).0;
        let target = self.symbol(node);
        if local == 0 {
            return;
        }
        // Distinct public modules can share declaration targets (path flavors).
        // Direct imports keep their own local provenance. A forwarded target is
        // usable only while every registration agrees on the same source API.
        if !self.ambiguous_native_targets.contains(&target) {
            if self
                .native_namespaces
                .get(&target)
                .is_some_and(|previous| *previous != module)
            {
                self.native_namespaces.remove(&target);
                self.ambiguous_native_targets.insert(target);
            } else {
                self.native_namespaces.insert(target, module);
            }
        }
        self.native_local_symbols.insert(local);
        self.native_local_symbols.insert(target);
        self.native_namespaces.insert(local, module);
    }

    fn bind_native_function(&mut self, node: Node, module: &'static str, member: &str) {
        let local = self.checker.get_symbol_at_location(node, false).0;
        let target = self.symbol(node);
        if local == 0 {
            return;
        }
        let binding = (module, member.to_owned());
        if !self.ambiguous_native_targets.contains(&target) {
            if self
                .native_functions
                .get(&target)
                .is_some_and(|previous| *previous != binding)
            {
                self.native_functions.remove(&target);
                self.ambiguous_native_targets.insert(target);
            } else {
                self.native_functions.insert(target, binding.clone());
            }
        }
        self.native_local_symbols.insert(local);
        self.native_functions.insert(local, binding);
    }

    fn bind_native_member(&mut self, node: Node, module: &'static str, member: &str) {
        let namespace = Self::native_member_namespace(module, member);
        if let Some(namespace) = namespace {
            self.bind_native_namespace(node, namespace);
        } else {
            self.bind_native_function(node, module, member);
        }
    }

    fn native_member_namespace(module: &'static str, member: &str) -> Option<&'static str> {
        match (module, member) {
            ("path" | "path/win32", "posix") => Some("path"),
            ("path" | "path/win32", "win32") => Some("path/win32"),
            ("fs", "promises") => Some("fs/promises"),
            ("dns", "promises") => Some("dns/promises"),
            ("readline", "promises") => Some("readline/promises"),
            ("stream", "promises") => Some("stream/promises"),
            ("timers", "promises") => Some("timers/promises"),
            ("util", "types") => Some("util/types"),
            _ => None,
        }
    }

    fn bind_native_pattern(&mut self, pattern: Node, module: &'static str) {
        if pattern.kind() != SyntaxKind::ObjectBindingPattern {
            return;
        }
        for element in pattern.elements() {
            if element.kind() != SyntaxKind::BindingElement || !element.dot_dot_dot_token().is_nil()
            {
                continue;
            }
            let member = element.property_name_or_name().text();
            if element.name().kind() == SyntaxKind::Identifier {
                self.bind_native_member(element.name(), module, member);
            } else if element.name().kind() == SyntaxKind::ObjectBindingPattern
                && let Some(namespace) = Self::native_member_namespace(module, member)
            {
                self.bind_native_pattern(element.name(), namespace);
            }
        }
    }

    /// A function value whose dynamic call throws JSR1031: `typeof` sees a
    /// function and feature tests are truthy, while direct source calls keep
    /// their native lowering.
    fn unported_function_value(&mut self, helper_name: &str, name: &str, node: Node) -> Expr {
        let arguments = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let mut helper = helpers::Helper::new(
            helper_name,
            vec![arguments.clone()],
            Type::Dyn,
            self.loc(node),
        );
        helper.function.rest = true;
        helper.function.body.push(Stmt::Return {
            value: Some(Expr::LibCall {
                r#fn: "dyn.unportedValue".into(),
                args: vec![Expr::DynFrom {
                    value: Box::new(Expr::StrLit {
                        value: name.into(),
                        r#type: Type::String,
                        loc: helper.loc(),
                    }),
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                }],
                r#type: Type::Dyn,
                loc: helper.loc(),
            }),
            loc: helper.loc(),
        });
        Expr::Closure {
            fn_name: self.install_helper(helper.function),
            captures: vec![],
            r#type: Type::Func {
                rest: true,
                params: vec![arguments],
                ret: Box::new(Type::Dyn),
            },
            loc: self.loc(node),
        }
    }

    fn native_require_pattern_value(&mut self, pattern: Node) -> Result<Expr, String> {
        if pattern.kind() == SyntaxKind::Identifier {
            if let Some(value) = self.replaced_member_value(pattern)? {
                return Ok(value);
            }
            let native = self.native_symbol(pattern);
            let binding = self.native_functions.get(&native).cloned();
            // A destructured data export needs the same object as a
            // namespace read. It is not a reference to a function.
            if let Some((module, member)) = &binding
                && matches!(
                    (*module, member.as_str()),
                    ("http", "METHODS") | ("http" | "https", "globalAgent")
                )
            {
                let namespace = self.native_module_namespace_value(pattern, module)?;
                return Ok(self.dynamic_get(
                    pattern,
                    namespace,
                    Expr::StrLit {
                        value: member.clone(),
                        r#type: Type::String,
                        loc: self.loc(pattern),
                    },
                ));
            }
            let class = binding
                .as_ref()
                .and_then(|(module, member)| self.native_module_class(pattern, module, member));
            if let Some(class) = class {
                if self.declared_symbol(native) {
                    self.classes.register_symbol(native, class);
                }
                let resolved = self.symbol(pattern);
                if self.declared_symbol(resolved) {
                    self.classes.register_symbol(resolved, class);
                }
                // The destructured name is a per-file local symbol; the module
                // export it aliases (`http.Agent` elsewhere) names the same class.
                let local = self.checker.get_symbol_at_location(pattern, false);
                if local.0 != 0 && self.checker.sym(local).flags.intersects(SymbolFlags::ALIAS) {
                    let target = self.checker.get_aliased_symbol(local).0;
                    if self.declared_symbol(target) {
                        self.classes.register_symbol(target, class);
                    }
                }
                let value = self.class_ref(class, pattern, None)?;
                return self.coerce(value, Type::Dyn, pattern);
            }
            let value = self.expression(pattern)?;
            // A member whose calls lower natively but that has no function
            // value form (`crypto.createHash`) would read its own still-TDZ
            // binding here. Bind an explicit refusing function instead: its
            // native call sites are unaffected, `typeof` sees a function, and
            // a dynamic call through the value throws JSR1031.
            if let (Some((module, member)), Expr::VarRef { local_id, .. }) = (&binding, &value)
                && self
                    .binding(pattern)
                    .is_ok_and(|local| local.id == *local_id)
            {
                let closure = self.unported_function_value(
                    &format!(
                        "native_{}_{}_unported_value",
                        module.replace('/', "_"),
                        member
                    ),
                    &format!("{module}.{member}"),
                    pattern,
                );
                return self.coerce(closure, Type::Dyn, pattern);
            }
            return self.coerce(value, Type::Dyn, pattern);
        }
        if pattern.kind() != SyntaxKind::ObjectBindingPattern {
            return Err(self.refuse(
                pattern,
                "native require bindings need named non-rest object members",
            ));
        }
        let mut fields = Vec::new();
        for element in pattern.elements() {
            if element.kind() != SyntaxKind::BindingElement
                || !element.dot_dot_dot_token().is_nil()
                || !matches!(
                    element.name().kind(),
                    SyntaxKind::Identifier | SyntaxKind::ObjectBindingPattern
                )
            {
                return Err(self.refuse(
                    element,
                    "native require bindings need named non-rest object members",
                ));
            }
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: element.property_name_or_name().text().to_owned(),
                    r#type: Type::String,
                    loc: self.loc(element),
                },
                value: self.native_require_pattern_value(element.name())?,
            });
        }
        Ok(Expr::DynObjLit {
            fields,
            r#type: Type::Dyn,
            loc: self.loc(pattern),
        })
    }

    fn native_import(&mut self, node: Node, module: &'static str) {
        fn walk(node: Node, nodes: &mut Vec<Node>) {
            nodes.push(node);
            node.for_each_child(&mut |child: Node| {
                walk(child, nodes);
                false
            });
        }
        let mut nodes = Vec::new();
        walk(node, &mut nodes);
        let clause = node.import_clause();
        let default = if clause.is_nil() {
            Node::NIL
        } else {
            clause.name()
        };
        if !default.is_nil() {
            self.bind_native_namespace(default, module);
        }
        for node in nodes {
            if node.is_type_only() {
                continue;
            }
            match node.kind() {
                SyntaxKind::ImportSpecifier | SyntaxKind::ExportSpecifier => {
                    let member = node.property_name_or_name().text();
                    self.bind_native_member(node.name(), module, member);
                }
                SyntaxKind::NamespaceImport => {
                    self.bind_native_namespace(node.name(), module);
                }
                _ => {}
            }
        }
    }

    fn native_namespace(&mut self, node: Node) -> Option<&'static str> {
        self.native_namespace_binding(node)
            .filter(|module| !self.reads_replaced_member(node, module))
    }

    fn native_namespace_binding(&mut self, node: Node) -> Option<&'static str> {
        if node.kind() == SyntaxKind::CallExpression
            && let Some(module) = self.native_require_calls.get(&declarations::Key::of(node))
        {
            return Some(*module);
        }
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.native_symbol(node);
            if let Some(module) = self.native_namespaces.get(&symbol) {
                return Some(*module);
            }
            if node.text() == "Bun" {
                let id = self.checker.get_symbol_at_location(node, false);
                if id.0 != 0
                    && self.checker.sym(id).declarations.iter().any(|declaration| {
                        !declaration.is_nil() && {
                            let path = &source_file_info(
                                source_frontend::prelude::get_source_file_of_node(*declaration),
                            )
                            .file_name;
                            path.contains("bun-types")
                        }
                    })
                {
                    return Some("Bun");
                }
            }
            if node.text() == "process" {
                let symbol = self.checker.get_symbol_at_location(node, false);
                if symbol.0 == 0 {
                    // Standalone JS has no ambient @types/node declarations.
                    // A lexical parameter or declaration still has a symbol.
                    return parameter_abi::is_javascript(node).then_some("process");
                }
                let symbol = self.checker.sym(symbol);
                // Ambient globals frequently have no `value_declaration`: the
                // checker only records their merged declaration set.  Looking
                // at the value declaration alone made `process` disappear when
                // an async try/catch body was split into a continuation.
                let native_process = std::iter::once(symbol.value_declaration)
                    .chain(symbol.declarations.iter().copied())
                    .filter(|declaration| !declaration.is_nil())
                    .any(|declaration| {
                        let file = source_frontend::ast::get_source_file_of_node(declaration);
                        let path = &source_file_info(file).file_name;
                        path.contains("/node_modules/@types/node/")
                            || path.contains("\\node_modules\\@types\\node\\")
                            || path.contains("bun-types")
                    });
                if native_process {
                    return Some("process");
                }
            }
            if node.text() == "crypto" {
                let symbol = self.checker.get_symbol_at_location(node, false);
                if symbol.0 != 0
                    && self
                        .checker
                        .sym(symbol)
                        .declarations
                        .iter()
                        .any(|declaration| {
                            if declaration.is_nil() {
                                return false;
                            }
                            let path = &source_file_info(
                                source_frontend::ast::get_source_file_of_node(*declaration),
                            )
                            .file_name;
                            path.ends_with("lib.dom.d.ts")
                                || path.contains("bun-types")
                                || path.contains("@types/node")
                        })
                {
                    return Some("crypto");
                }
            }
        } else if node.kind() == SyntaxKind::PropertyAccessExpression {
            if node.name().text() == "crypto"
                && node.expression().kind() == SyntaxKind::Identifier
                && node.expression().text() == "globalThis"
            {
                let symbol = self
                    .checker
                    .get_symbol_at_location(node.expression(), false);
                let declared_ambient = symbol.0 != 0
                    && self
                        .checker
                        .sym(symbol)
                        .declarations
                        .iter()
                        .any(|declaration| {
                            if declaration.is_nil() {
                                return false;
                            }
                            let path = &source_file_info(
                                source_frontend::ast::get_source_file_of_node(*declaration),
                            )
                            .file_name;
                            crate::project::standard_lib_name(path).is_some()
                                || path.contains("bun-types")
                        });
                let lexical = symbol.0 != 0
                    && (self.bindings.contains_key(&symbol.0)
                        || self.module_bindings.contains_key(&symbol.0)
                        || self
                            .outer
                            .iter()
                            .rev()
                            .any(|scope| scope.contains_key(&symbol.0)));
                let ambient = declared_ambient || symbol.0 != 0 && !lexical;
                if ambient {
                    return Some("crypto");
                }
            }
            let base = self.native_namespace(node.expression())?;
            if node.name().text() == "default" {
                // TypeScript's CommonJS `__importDefault(require("node:*"))`
                // wrapper exposes the builtin namespace through `.default`.
                // The wrapper itself is erased; preserve the module routing.
                return Some(base);
            }
            if base == "Bun" && node.name().text() == "TOML" {
                return Some("Bun.TOML");
            }
            if let Some(namespace) = Self::native_member_namespace(base, node.name().text()) {
                return Some(namespace);
            }
        }
        None
    }

    fn native_dynamic_result_binding(&mut self, node: Node) -> Option<(&'static str, String)> {
        let node = primitives::primitive_source(node);
        if node.kind() != SyntaxKind::CallExpression {
            return None;
        }
        let callee = primitives::primitive_source(node.expression());
        let binding = if callee.kind() == SyntaxKind::Identifier {
            let symbol = self.native_symbol(callee);
            self.native_functions.get(&symbol).cloned()
        } else if callee.kind() == SyntaxKind::PropertyAccessExpression {
            self.native_namespace(callee.expression())
                .map(|module| (module, callee.name().text().to_owned()))
        } else {
            None
        };
        let (module, member) = binding?;
        builtins::source(module, &member)
            .is_some_and(|api| {
                !api.operations.is_empty()
                    && api
                        .operations
                        .iter()
                        .all(|operation| operation.result == Type::Dyn)
            })
            .then_some((module, member))
    }

    fn erased_concat_call(
        &mut self,
        node: Node,
        member: Node,
        receiver: Expr,
    ) -> Result<Expr, String> {
        // An unchecked JSDoc string view may be an Array at runtime.
        // Dispatch on the original erased value.
        let owner = if let Expr::DynCheck { value, .. } = receiver {
            *value
        } else {
            self.coerce(receiver, Type::Dyn, member.expression())?
        };
        Ok(Expr::DynInvoke {
            recv: Box::new(owner),
            callee_name: "concat".into(),
            method: "concat".into(),
            args: self.dynamic_call_arguments(node)?,
            optional: false,
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    fn dynamic_call_arguments(&mut self, call: Node) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        for argument in call.arguments() {
            // An assertion about an erased or primitive value does not check it.
            let source = primitives::primitive_source(argument);
            let erased = source != argument
                && matches!(
                    self.ty(source),
                    Ok(Type::Dyn | Type::String | Type::F64 | Type::Bool)
                );
            let value = self.expression(if erased { source } else { argument })?;
            // The callee can inspect symbol keys on an argument, including
            // inherited methods that the caller never invokes itself.
            self.materialize_erased_symbol_methods(&value.ty())?;
            args.push(self.coerce(value, Type::Dyn, argument)?);
        }
        Ok(args)
    }

    fn native_dynamic_result_call(&mut self, node: Node) -> bool {
        self.native_dynamic_result_binding(node).is_some()
            || self.object_descriptor_result(node)
            || self.byte_subclass_species_call(node)
    }

    /// `const entries = stack.slice(2)` after `Array.isArray(stack)` (pino's
    /// getCallers) in JavaScript: the checker's `string & any[]` receiver
    /// cannot decide which method runs, so the binding holds the live result.
    pub(super) fn intersection_receiver_call(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.is_nil()
            || node.kind() != SyntaxKind::CallExpression
            || node.expression().kind() != SyntaxKind::PropertyAccessExpression
            || !parameter_abi::is_javascript(node)
        {
            return false;
        }
        let receiver = self
            .checker
            .get_type_at_location(node.expression().expression());
        self.checker
            .ty(receiver)
            .flags
            .intersects(TypeFlags::INTERSECTION)
    }

    fn owning_function_result_call(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.is_nil() || node.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let symbol = self.call_target(node.expression(), &mut HashSet::new());
        symbol != 0
            && self.nominal_return_functions.contains(&symbol)
            && self.functions.source_node(symbol).is_some_and(|source| {
                source.asterisk_token().is_nil()
                    && !source.modifier_flags().intersects(ModifierFlags::ASYNC)
            })
    }

    // An inferred local initialized from an asserted array lookup still
    // owns the actual JavaScript value, including an absent slot. The `!`
    // assertion changes no runtime value.
    fn inferred_nonnull_array_element(&mut self, declaration: Node) -> bool {
        if !declaration.type_().is_nil() || declaration.initializer().is_nil() {
            return false;
        }
        let initializer = declaration.initializer();
        if initializer.kind() != SyntaxKind::NonNullExpression {
            return false;
        }
        let access = primitives::primitive_source(initializer);
        access.kind() == SyntaxKind::ElementAccessExpression
            && matches!(self.ty(access.expression()), Ok(Type::Array { .. }))
    }

    fn inferred_nonnull_array_removal(&mut self, declaration: Node) -> bool {
        if !declaration.type_().is_nil()
            || declaration.initializer().is_nil()
            || declaration.initializer().kind() != SyntaxKind::NonNullExpression
        {
            return false;
        }
        let call = primitives::primitive_source(declaration.initializer());
        if call.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let member = call.expression();
        member.kind() == SyntaxKind::PropertyAccessExpression
            && matches!(member.name().text(), "pop" | "shift")
            && matches!(self.ty(member.expression()), Ok(Type::Array { .. }))
    }

    fn object_descriptor_result(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.is_nil()
            || node.kind() != SyntaxKind::CallExpression
            || !parameter_abi::is_javascript(node)
        {
            return false;
        }
        let member = node.expression();
        member.kind() == SyntaxKind::PropertyAccessExpression
            && member.name().text() == "getOwnPropertyDescriptor"
            && self.standard_object(member.expression())
    }

    fn native_computed_symbol_result_call(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.kind() == SyntaxKind::ConditionalExpression {
            return self.native_computed_symbol_result_call(node.when_true())
                || self.native_computed_symbol_result_call(node.when_false());
        }
        if node.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let member = primitives::primitive_source(node.expression());
        if member.kind() != SyntaxKind::ElementAccessExpression {
            return false;
        }
        let key = primitives::primitive_source(member.argument_expression());
        key.kind() == SyntaxKind::PropertyAccessExpression
            && self.standard_symbol(key.expression())
            && ir::well_known_symbol(&format!("sym.{}", key.name().text())).is_some()
    }

    fn native_callable_value(&mut self, node: Node) -> bool {
        if self.timer_callable_value(node) {
            return true;
        }
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.native_symbol(node);
            if cfg!(windows)
                && self
                    .native_functions
                    .get(&symbol)
                    .is_some_and(|(module, member)| {
                        *module == "process"
                            && matches!(
                                member.as_str(),
                                "getuid" | "getgid" | "geteuid" | "getegid"
                            )
                    })
            {
                return false;
            }
            // `const { isMainThread } = require('worker_threads')`: a registered
            // data property is not a function.
            if let Some((module, member)) = self.native_functions.get(&symbol)
                && (builtins::property(module, member).is_some()
                    || builtins::node_constant(module, member))
            {
                return false;
            }
            return self.native_functions.contains_key(&symbol);
        }
        if cfg!(windows)
            && node.kind() == SyntaxKind::PropertyAccessExpression
            && matches!(
                node.name().text(),
                "getuid" | "getgid" | "geteuid" | "getegid"
            )
            && self.native_namespace(node.expression()) == Some("process")
        {
            return false;
        }
        node.kind() == SyntaxKind::PropertyAccessExpression
            && self
                .native_namespace(node.expression())
                .is_some_and(|module| builtins::source(module, node.name().text()).is_some())
    }

    fn native_property_read(&mut self, node: Node) -> Option<Expr> {
        let (module, member) = if node.kind() == SyntaxKind::Identifier {
            let symbol = self.native_symbol(node);
            self.native_functions.get(&symbol).cloned()?
        } else if node.kind() == SyntaxKind::PropertyAccessExpression {
            (
                self.native_namespace(node.expression())?,
                node.name().text().to_owned(),
            )
        } else {
            return None;
        };
        let property = builtins::property(module, &member)?;
        if !property.args.is_empty() {
            return None;
        }
        Some(Expr::LibCall {
            r#fn: property.ir.into(),
            args: vec![],
            r#type: property.result,
            loc: self.loc(node),
        })
    }

    /// Materialize a registered direct native call as an ordinary JavaScript
    /// function value. Keeping this adapter driven by the builtin manifest
    /// prevents direct-call and callback support from drifting apart while
    /// leaving overload- and syntax-sensitive lowerings on their dedicated
    /// frontend paths.
    fn native_function_value(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let (module, member) = if node.kind() == SyntaxKind::Identifier {
            let symbol = self.native_symbol(node);
            let Some(binding) = self.native_functions.get(&symbol).cloned() else {
                return Ok(None);
            };
            binding
        } else if node.kind() == SyntaxKind::PropertyAccessExpression {
            let Some(module) = self.native_namespace(node.expression()) else {
                return Ok(None);
            };
            let declaration = node.parent();
            if declaration.kind() == SyntaxKind::VariableDeclaration
                && declaration.name().kind() == SyntaxKind::Identifier
                && primitives::primitive_source(declaration.initializer()) == node
                && {
                    let native = self.native_symbol(declaration.name());
                    self.native_functions
                        .get(&native)
                        .is_some_and(|(module, member)| {
                            classes::node_streams::exported(module, member).is_some()
                                || matches!(
                                    (*module, member.as_str()),
                                    ("console", "Console")
                                        | ("http" | "https", "Agent")
                                        | ("events", "EventEmitter")
                                )
                        })
                }
            {
                // `const Readable = require('stream').Readable`: the same
                // native class as `const { Readable } = require('stream')`;
                // the module object only carries function members.
                return Ok(Some(self.native_require_pattern_value(declaration.name())?));
            }
            (module, node.name().text().to_owned())
        } else {
            return Ok(None);
        };
        self.native_function_binding_value(node, module, &member)
    }

    fn native_function_binding_value(
        &mut self,
        node: Node,
        module: &'static str,
        member: &str,
    ) -> Result<Option<Expr>, String> {
        // Both operations have specialized direct-call lowering. They also
        // escape as ordinary values in compiled CommonJS, for example
        // (0, util.promisify)(fs.readFile). Keep the callback's variadic ABI
        // so the appended callback follows either path or path + options.
        if matches!((module, member), ("http" | "https", "Agent")) {
            let class = self.node_http_agent_class(node, module == "https");
            return self.class_ref(class, node, None).map(Some);
        }
        if matches!((module, member), ("http" | "https", "globalAgent")) {
            let namespace = self.native_module_namespace_value(node, module)?;
            let key = Expr::StrLit {
                value: member.to_owned(),
                r#type: Type::String,
                loc: self.loc(node),
            };
            return Ok(Some(self.dynamic_get(node, namespace, key)));
        }
        if builtins::util_text_function(module, member)
            || (builtins::hosted_function(module, member)
                && (builtins::uses_streams(module, member) || parameter_abi::is_javascript(node)))
        {
            if builtins::uses_streams(module, member) {
                self.node_stream_class(node, classes::node_streams::READABLE);
            }
            return Ok(Some(self.node_module_constant(node, module, member)));
        }
        let transport = match (module, member) {
            ("util", "promisify") => Some(("util.promisify", false)),
            ("fs", "readFile") => Some(("fs.callbackReadFile", true)),
            _ => None,
        };
        if let Some((operation, rest)) = transport {
            let params = vec![if rest {
                Type::Array {
                    elem: Box::new(Type::Dyn),
                }
            } else {
                Type::Dyn
            }];
            let mut helper = helpers::Helper::new(
                &format!("native_{module}_{member}_value"),
                params.clone(),
                Type::Dyn,
                self.loc(node),
            );
            helper.function.rest = rest;
            helper.function.body.push(Stmt::Return {
                value: Some(Expr::LibCall {
                    r#fn: operation.into(),
                    args: vec![helper.read(&helper.param(0))],
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                }),
                loc: helper.loc(),
            });
            return Ok(Some(Expr::Closure {
                fn_name: self.install_helper(helper.function),
                captures: vec![],
                r#type: Type::Func {
                    params,
                    ret: Box::new(Type::Dyn),
                    rest,
                },
                loc: self.loc(node),
            }));
        }
        let Some(api) = builtins::source(module, member) else {
            if builtins::node_constant(module, member) {
                let value = self.node_module_constant(node, module, member);
                // Typed source sees the declared primitive type.
                if !parameter_abi::is_javascript(node)
                    && let Ok(ty @ (Type::String | Type::F64 | Type::Bool)) = self.ty(node)
                {
                    return self.coerce(value, ty, node).map(Some);
                }
                return Ok(Some(value));
            }
            // An unported TLS/HTTP2/DNS export (`import { TLSSocket } from
            // 'node:tls'`, `import { Resolver } from 'node:dns'`) is a
            // function value whose call or construction throws JSR1031,
            // matching the runtime-refusal rule for its calls.
            if module == "http2" && member == "constants" {
                // Data, not an unported call: grpc-js destructures header
                // names from it when its transport module loads.
                return Ok(Some(Expr::LibCall {
                    r#fn: "http2.constants".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                }));
            }
            if matches!(module, "tls" | "http2" | "dns" | "dns/promises") {
                return Ok(Some(self.unported_function_value(
                    &format!("native_{module}_{member}_unported"),
                    &format!("{module}.{member}"),
                    node,
                )));
            }
            return Ok(None);
        };
        if cfg!(windows)
            && module == "process"
            && matches!(member, "getuid" | "getgid" | "geteuid" | "getegid")
        {
            return Ok(Some(Expr::UnitLit {
                unit: "undefined",
                r#type: Type::Undefined,
                loc: self.loc(node),
            }));
        }
        if module == "fs/promises" && api.lowering == builtins::Lowering::Special {
            return self.fs_promise_function_value(node, member);
        }
        if matches!(
            api.lowering,
            builtins::Lowering::PathVariadic | builtins::Lowering::PathBasename
        ) && let [builtin] = api.operations.as_slice()
        {
            // `const utils = { join, basename }`: the function value keeps the
            // call-site contract of the variadic/optional-suffix lowering.
            let variadic = api.lowering == builtins::Lowering::PathVariadic;
            let params = if variadic {
                vec![builtins::strings()]
            } else {
                vec![Type::String, Type::Dyn]
            };
            let mut helper = helpers::Helper::new(
                &format!("native_{}_{}_value", module.replace('/', "_"), member),
                params.clone(),
                builtin.result.clone(),
                self.loc(node),
            );
            let args = if variadic {
                vec![helper.read(&helper.param(0))]
            } else {
                let loc = helper.loc();
                let suffix = helper.read(&helper.param(1));
                vec![
                    helper.read(&helper.param(0)),
                    Expr::Ternary {
                        cond: Box::new(Expr::DynTest {
                            value: Box::new(suffix.clone()),
                            test: "undefined".into(),
                            negated: false,
                            r#type: Type::Bool,
                            loc: loc.clone(),
                        }),
                        then: Box::new(Expr::StrLit {
                            value: String::new(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        else_: Box::new(Expr::DynCheck {
                            value: Box::new(suffix),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        r#type: Type::String,
                        loc,
                    },
                ]
            };
            let call = Expr::LibCall {
                r#fn: builtin.ir.into(),
                args,
                r#type: builtin.result.clone(),
                loc: helper.loc(),
            };
            helper.function.body.push(Stmt::Return {
                value: Some(call),
                loc: helper.loc(),
            });
            if variadic {
                helper.function.rest = true;
            }
            return Ok(Some(Expr::Closure {
                fn_name: self.install_helper(helper.function),
                captures: vec![],
                r#type: Type::Func {
                    params,
                    ret: Box::new(builtin.result.clone()),
                    rest: variadic,
                },
                loc: self.loc(node),
            }));
        }
        let builtin = if module == "crypto" && member == "createSign" {
            api.operations
                .iter()
                .find(|operation| operation.ir == "crypto.signNew")
                .expect("registered Sign constructor")
        } else {
            // Single-operation Buffer helpers (`isUtf8`, `isAscii`) have the
            // same direct value contract as ordinary direct builtins.
            if !(api.lowering == builtins::Lowering::Direct
                || (api.lowering == builtins::Lowering::Buffer && module == "buffer"))
                || api.operations.len() != 1
            {
                return Ok(None);
            }
            &api.operations[0]
        };
        self.ensure_exception_classes(node)?;
        let mut helper = helpers::Helper::new(
            &format!("native_{}_{}_value", module.replace('/', "_"), member),
            builtin.args.clone(),
            builtin.result.clone(),
            self.loc(node),
        );
        let args = (0..builtin.args.len())
            .map(|index| helper.read(&helper.param(index)))
            .collect();
        let call = Expr::LibCall {
            r#fn: builtin.ir.into(),
            args,
            r#type: builtin.result.clone(),
            loc: helper.loc(),
        };
        if builtin.result == Type::Void {
            helper.function.body.push(Stmt::Expression {
                expr: call,
                loc: helper.loc(),
            });
            helper.function.body.push(Stmt::Return {
                value: None,
                loc: helper.loc(),
            });
        } else {
            helper.function.body.push(Stmt::Return {
                value: Some(call),
                loc: helper.loc(),
            });
        }
        let r#type = Type::Func {
            params: builtin.args.clone(),
            ret: Box::new(builtin.result.clone()),
            rest: false,
        };
        Ok(Some(Expr::Closure {
            fn_name: self.install_helper(helper.function),
            captures: vec![],
            r#type,
            loc: self.loc(node),
        }))
    }

    // Top-level functions live in the function graph, outside the lexical
    // storage maps. A local declaration such as function fetch() shadows
    // its global namesake even when referenced before the declaration.
    fn ambient_reference(&self, symbol: u32) -> bool {
        !self.bindings.contains_key(&symbol)
            && !self.module_bindings.contains_key(&symbol)
            && !self.functions.contains(symbol)
            && !self.outer.iter().any(|scope| scope.contains_key(&symbol))
    }

    /// The unshadowed `require` of a CommonJS module (always a function).
    fn commonjs_require_reference(&mut self, node: Node) -> bool {
        let operand = receivers::reference_node(node);
        operand.kind() == SyntaxKind::Identifier
            && operand.text() == "require"
            && commonjs::is_module(get_source_file_of_node(operand))
            && {
                let symbol = self.symbol(operand);
                self.ambient_reference(symbol)
            }
    }

    /// An identifier bound to a `function` declaration or to a `var/let/const`
    /// initialized with a `function` expression (not an arrow or a class).
    fn ordinary_function_reference(&mut self, node: Node) -> Option<Node> {
        if node.kind() != SyntaxKind::Identifier {
            return None;
        }
        let symbol = self.symbol(node);
        if symbol == 0 || self.class_symbol(node).is_some() {
            return None;
        }
        let declaration = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .value_declaration;
        if declaration.is_nil() {
            return None;
        }
        let ordinary = declaration.kind() == SyntaxKind::FunctionDeclaration
            && !declaration.body().is_nil()
            || (declaration.kind() == SyntaxKind::VariableDeclaration
                && !declaration.initializer().is_nil()
                && primitives::primitive_source(declaration.initializer()).kind()
                    == SyntaxKind::FunctionExpression);
        (ordinary && parameter_abi::is_javascript(node)).then_some(node)
    }

    /// JavaScript calls that are resolved on the module object at runtime:
    /// inherited methods (`constants.hasOwnProperty(name)`), and unported
    /// exports in a dependency, whose use the project does not control.
    fn dynamic_module_call(&self, node: Node, module: &str, member: &str) -> bool {
        parameter_abi::is_javascript(node)
            && builtins::node_exports(module).is_some_and(|members| {
                !members
                    .split(' ')
                    .any(|name| name.trim_matches(['-', '=']) == member)
                    || source_file_info(get_source_file_of_node(node))
                        .file_name
                        .contains("/node_modules/")
            })
    }

    /// A constant member of a builtin module (`os.EOL`, `os.constants`). An
    /// object member is the same object at every read.
    fn node_module_constant(&self, node: Node, module: &str, member: &str) -> Expr {
        let text = |value: &str| Expr::StrLit {
            value: value.to_owned(),
            r#type: Type::String,
            loc: self.loc(node),
        };
        Expr::LibCall {
            r#fn: "dyn.moduleConstant".into(),
            args: vec![text(module), text(member)],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }
    }

    /// A call of the function value `module.member`, which checks its arguments
    /// when it runs.
    fn hosted_call(&mut self, node: Node, module: &str, member: &str) -> Result<Expr, String> {
        Ok(Expr::LibCall {
            r#fn: "dyn.callSpread".into(),
            args: vec![
                self.node_module_constant(node, module, member),
                self.erased_arguments(node)?,
            ],
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    /// A function that refuses the module member named by its first argument.
    fn unported_member_function(&mut self, node: Node) -> Expr {
        let arguments = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let mut helper = helpers::Helper::new(
            "native_module_member_unported",
            vec![arguments.clone()],
            Type::Dyn,
            self.loc(node),
        );
        helper.function.rest = true;
        let name = Expr::ArrayGet {
            arr: Box::new(helper.read(&helper.param(0))),
            index: Box::new(helper.number(0.0)),
            r#type: Type::Dyn,
            loc: helper.loc(),
        };
        helper.function.body.push(Stmt::Return {
            value: Some(Expr::LibCall {
                r#fn: "dyn.unportedConstruct".into(),
                args: vec![name],
                r#type: Type::Dyn,
                loc: helper.loc(),
            }),
            loc: helper.loc(),
        });
        Expr::Closure {
            fn_name: self.install_helper(helper.function),
            captures: vec![],
            r#type: Type::Func {
                rest: true,
                params: vec![arguments],
                ret: Box::new(Type::Dyn),
            },
            loc: self.loc(node),
        }
    }

    /// `require('fs')` as a value. One function per module builds the object,
    /// so a program with many references carries its members once.
    fn native_module_namespace_value(
        &mut self,
        node: Node,
        module: &'static str,
    ) -> Result<Expr, String> {
        if module == "process" {
            return Ok(Expr::Intrinsic {
                name: "global.process".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if module == "buffer" {
            // safer-buffer enumerates and copies the whole module object.
            return Ok(Expr::Intrinsic {
                name: "global.bufferModule".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        let name = format!("module_{}", module.replace(['/', ':', '-'], "_"));
        let key = (name, vec![], Type::Dyn);
        let callee = if let Some(callee) = self.helpers.get(&key) {
            callee.clone()
        } else {
            let namespace = self.native_module_namespace(node, module)?;
            let mut helper = helpers::Helper::new(&key.0, vec![], Type::Dyn, self.loc(node));
            helper.function.body.push(Stmt::Return {
                value: Some(namespace),
                loc: helper.loc(),
            });
            self.install_helper(helper.function)
        };
        Ok(Expr::Call {
            callee,
            args: vec![],
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    fn native_module_namespace(
        &mut self,
        node: Node,
        module: &'static str,
    ) -> Result<Expr, String> {
        let mut fields = Vec::new();
        let mut named = Vec::new();
        for member in builtins::property_members(module) {
            let Some(property) = builtins::property(module, member) else {
                continue;
            };
            if named.contains(&member) {
                continue;
            }
            let value = Expr::LibCall {
                r#fn: property.ir.into(),
                args: vec![],
                r#type: property.result,
                loc: self.loc(node),
            };
            named.push(member);
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: member.into(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value: self.coerce(value, Type::Dyn, node)?,
            });
        }
        for (owner, member) in [
            ("dns", "promises"),
            ("fs", "promises"),
            ("path", "win32"),
            ("readline", "promises"),
            ("stream", "promises"),
            ("timers", "promises"),
            ("util", "types"),
        ] {
            if owner == module
                && let Some(namespace) = Self::native_member_namespace(module, member)
            {
                named.push(member);
                fields.push(ir::DynamicField {
                    key: Expr::StrLit {
                        value: member.into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                    value: self.native_module_namespace_value(node, namespace)?,
                });
            }
        }
        if module == "crypto" {
            let webcrypto = Expr::Intrinsic {
                name: "global.webcrypto".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            let text = |value: &str| Expr::StrLit {
                value: value.into(),
                r#type: Type::String,
                loc: self.loc(node),
            };
            let subtle = self.dynamic_get(node, webcrypto.clone(), text("subtle"));
            for (member, value) in [("webcrypto", webcrypto), ("subtle", subtle)] {
                named.push(member);
                fields.push(ir::DynamicField {
                    key: text(member),
                    value,
                });
            }
        }
        if module == "http" {
            for (member, operation) in [
                ("IncomingMessage", "http.incomingMessageConstructor"),
                ("ServerResponse", "http.serverResponseConstructor"),
            ] {
                named.push(member);
                fields.push(ir::DynamicField {
                    key: Expr::StrLit {
                        value: member.into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                    value: Expr::LibCall {
                        r#fn: operation.into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    },
                });
            }
            // Node 24's sorted set of methods exposed by the HTTP parser.
            // Store it on the cached namespace so aliases see the same array.
            let elems = [
                "ACL",
                "BIND",
                "CHECKOUT",
                "CONNECT",
                "COPY",
                "DELETE",
                "GET",
                "HEAD",
                "LINK",
                "LOCK",
                "M-SEARCH",
                "MERGE",
                "MKACTIVITY",
                "MKCALENDAR",
                "MKCOL",
                "MOVE",
                "NOTIFY",
                "OPTIONS",
                "PATCH",
                "POST",
                "PROPFIND",
                "PROPPATCH",
                "PURGE",
                "PUT",
                "QUERY",
                "REBIND",
                "REPORT",
                "SEARCH",
                "SOURCE",
                "SUBSCRIBE",
                "TRACE",
                "UNBIND",
                "UNLINK",
                "UNLOCK",
                "UNSUBSCRIBE",
            ]
            .into_iter()
            .map(|value| Expr::StrLit {
                value: value.into(),
                r#type: Type::String,
                loc: self.loc(node),
            })
            .collect();
            let methods = Expr::ArrayLit {
                elems,
                r#type: builtins::strings(),
                loc: self.loc(node),
            };
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: "METHODS".into(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value: self.coerce(methods, Type::Dyn, node)?,
            });
        }
        // The runtime completes the namespace with these functions.
        let hosted = |member: &str| builtins::hosted_function(module, member);
        for member in builtins::direct_value_members(module) {
            if hosted(member) {
                continue;
            }
            let Some(value) = self.native_function_binding_value(node, module, member)? else {
                continue;
            };
            named.push(member);
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: member.to_owned(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value: self.coerce(value, Type::Dyn, node)?,
            });
        }
        // Members the native table ports only as direct calls (`fs.readFileSync`)
        // are still functions on the namespace object; calling one through it
        // throws JSR1031 instead of the member silently reading undefined.
        let mut members = builtins::call_members(module);
        if let Some(extra) = match module {
            "util" => Some("promisify"),
            "fs" => Some("readFile"),
            _ => None,
        } && !members.contains(&extra)
        {
            members.push(extra);
        }
        for member in members {
            if named.contains(&member) || hosted(member) {
                continue;
            }
            // Members with a specialised value form (path's variadic `join`
            // and optional-suffix `basename`) stay callable on the object.
            let value =
                if let Some(value) = self.native_function_binding_value(node, module, member)? {
                    value
                } else {
                    let name = format!("{module}.{member}");
                    let helper_name = format!(
                        "native_{}_{}_unported_value",
                        module.replace(['/', ':'], "_"),
                        member
                    );
                    self.unported_function_value(&helper_name, &name, node)
                };
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: member.to_owned(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value: self.coerce(value, Type::Dyn, node)?,
            });
        }
        // Heritage expressions read the actual namespace at runtime. Reuse
        // the same class identities as named imports and require patterns.
        if module == "stream" {
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: "prototype".into(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value: Expr::LibCall {
                    r#fn: "stream.legacyPrototype".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                },
            });
        }
        // `require('events').EventEmitter` and `inherits(X, require('events'))`
        // (sonic-boom): the module object carries the native classes.
        for member in [
            "Agent",
            "Console",
            "EventEmitter",
            "Readable",
            "Writable",
            "Duplex",
            "Transform",
            "PassThrough",
            "ReadStream",
            "WriteStream",
            "Deflate",
            "Inflate",
            "Gzip",
            "Gunzip",
            "DeflateRaw",
            "InflateRaw",
            "Unzip",
        ] {
            // The stream classes are part of a program that names them.
            if matches!(module, "fs" | "zlib") && !self.classes.exports_streams(module) {
                break;
            }
            if let Some(index) = self.native_module_class(node, module, member) {
                let class = self.class_ref(index, node, None)?;
                let value = self.coerce(class, Type::Dyn, node)?;
                fields.retain(
                    |field| !matches!(&field.key, Expr::StrLit { value, .. } if value == member),
                );
                fields.push(ir::DynamicField {
                    key: Expr::StrLit {
                        value: member.to_owned(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    },
                    value,
                });
            }
        }
        if matches!(module, "http" | "https") {
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: "globalAgent".to_owned(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value: self.global_agent(node, module == "https")?,
            });
        }
        // `const { constants } = http2` (grpc-js): the data table is a
        // namespace member even though no http2 call is ported.
        if module == "http2"
            && let Some(value) = self.native_function_binding_value(node, module, "constants")?
        {
            fields.push(ir::DynamicField {
                key: Expr::StrLit {
                    value: "constants".to_owned(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                value,
            });
        }
        // `require('events')` is one object per module in Node, so every
        // reference (`SonicBoom.super_ === EventEmitter`) shares it. Its
        // remaining members are completed from Node's export list.
        let refuse = self.unported_member_function(node);
        let refuse = self.coerce(refuse, Type::Dyn, node)?;
        Ok(Expr::LibCall {
            r#fn: "dyn.cachedNamespace".into(),
            args: vec![
                Expr::StrLit {
                    value: module.to_owned(),
                    r#type: Type::String,
                    loc: self.loc(node),
                },
                Expr::DynObjLit {
                    fields,
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                },
                refuse,
            ],
            r#type: Type::Dyn,
            loc: self.loc(node),
        })
    }

    fn fs_promise_function_value(
        &mut self,
        node: Node,
        member: &str,
    ) -> Result<Option<Expr>, String> {
        let params = match member {
            "mkdir" | "readFile" | "rm" => vec![Type::String, Type::Dyn],
            "appendFile" => vec![Type::String, Type::String, Type::String],
            "writeFile" => vec![Type::String, Type::String, Type::Dyn],
            _ => return Ok(None),
        };
        self.ensure_exception_classes(node)?;
        let loc = self.loc(node);
        let mut helper = helpers::Helper::new(
            &format!("native_fs_promises_{member}_value"),
            params.clone(),
            Type::Dyn,
            loc.clone(),
        );
        let reads = (0..params.len())
            .map(|index| helper.read(&helper.param(index)))
            .collect::<Vec<_>>();
        let dynamic_field = |object: &Expr, name: &str| Expr::DynKeyGet {
            value: Box::new(object.clone()),
            key: Box::new(Expr::StrLit {
                value: name.into(),
                r#type: Type::String,
                loc: loc.clone(),
            }),
            r#type: Type::Dyn,
            loc: loc.clone(),
        };
        let defaulted = |value: Expr, default: Expr, target: Type| Expr::Ternary {
            cond: Box::new(Expr::DynTest {
                value: Box::new(value.clone()),
                test: "undefined".into(),
                negated: false,
                r#type: Type::Bool,
                loc: loc.clone(),
            }),
            then: Box::new(default),
            else_: Box::new(Expr::DynCheck {
                value: Box::new(value),
                r#type: target.clone(),
                loc: loc.clone(),
            }),
            r#type: target,
            loc: loc.clone(),
        };
        let call = match member {
            "appendFile" => Expr::LibCall {
                r#fn: "fs.appendFilePromise".into(),
                args: vec![
                    reads[0].clone(),
                    reads[1].clone(),
                    Expr::NumLit {
                        value: 0o666 as f64,
                        spelling: Some("0o666".into()),
                        r#type: Type::F64,
                        loc: loc.clone(),
                    },
                    Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: loc.clone(),
                    },
                ],
                r#type: Type::Promise {
                    inner: Box::new(Type::Void),
                },
                loc: loc.clone(),
            },
            "mkdir" => {
                let mode = dynamic_field(&reads[1], "mode");
                let recursive = dynamic_field(&reads[1], "recursive");
                Expr::LibCall {
                    r#fn: "fs.mkdirPromise".into(),
                    args: vec![
                        reads[0].clone(),
                        defaulted(
                            mode,
                            Expr::NumLit {
                                value: -1.0,
                                spelling: None,
                                r#type: Type::F64,
                                loc: loc.clone(),
                            },
                            Type::F64,
                        ),
                        defaulted(
                            recursive,
                            Expr::BoolLit {
                                value: false,
                                r#type: Type::Bool,
                                loc: loc.clone(),
                            },
                            Type::Bool,
                        ),
                    ],
                    r#type: Type::Promise {
                        inner: Box::new(Type::Dyn),
                    },
                    loc: loc.clone(),
                }
            }
            "readFile" => Expr::LibCall {
                r#fn: "fs.readFilePromise".into(),
                args: vec![
                    reads[0].clone(),
                    Expr::DynCheck {
                        value: Box::new(reads[1].clone()),
                        r#type: Type::String,
                        loc: loc.clone(),
                    },
                ],
                r#type: Type::Promise {
                    inner: Box::new(Type::String),
                },
                loc: loc.clone(),
            },
            "rm" => {
                let recursive = dynamic_field(&reads[1], "recursive");
                let force = dynamic_field(&reads[1], "force");
                Expr::LibCall {
                    r#fn: "fs.rmPromise".into(),
                    args: vec![
                        reads[0].clone(),
                        defaulted(
                            recursive,
                            Expr::BoolLit {
                                value: false,
                                r#type: Type::Bool,
                                loc: loc.clone(),
                            },
                            Type::Bool,
                        ),
                        defaulted(
                            force,
                            Expr::BoolLit {
                                value: false,
                                r#type: Type::Bool,
                                loc: loc.clone(),
                            },
                            Type::Bool,
                        ),
                    ],
                    r#type: Type::Promise {
                        inner: Box::new(Type::Void),
                    },
                    loc: loc.clone(),
                }
            }
            "writeFile" => {
                let mode = dynamic_field(&reads[2], "mode");
                let flag = dynamic_field(&reads[2], "flag");
                let flush = dynamic_field(&reads[2], "flush");
                let exclusive = Expr::DynScalarEq {
                    left: Box::new(flag),
                    right: Box::new(Expr::DynFrom {
                        value: Box::new(Expr::StrLit {
                            value: "wx".into(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    }),
                    negated: false,
                    r#type: Type::Bool,
                    loc: loc.clone(),
                };
                let default_mode = Expr::Ternary {
                    cond: Box::new(exclusive.clone()),
                    then: Box::new(Expr::NumLit {
                        value: 0o666 as f64,
                        spelling: Some("0o666".into()),
                        r#type: Type::F64,
                        loc: loc.clone(),
                    }),
                    else_: Box::new(Expr::NumLit {
                        value: -1.0,
                        spelling: None,
                        r#type: Type::F64,
                        loc: loc.clone(),
                    }),
                    r#type: Type::F64,
                    loc: loc.clone(),
                };
                Expr::LibCall {
                    r#fn: "fs.writeFilePromise".into(),
                    args: vec![
                        reads[0].clone(),
                        reads[1].clone(),
                        defaulted(mode, default_mode, Type::F64),
                        exclusive,
                        defaulted(
                            flush,
                            Expr::BoolLit {
                                value: false,
                                r#type: Type::Bool,
                                loc: loc.clone(),
                            },
                            Type::Bool,
                        ),
                    ],
                    r#type: Type::Promise {
                        inner: Box::new(Type::Void),
                    },
                    loc: loc.clone(),
                }
            }
            _ => unreachable!("filtered fs/promises function value"),
        };
        let call = self.coerce(call, Type::Dyn, node)?;
        helper.function.body.push(Stmt::Return {
            value: Some(call),
            loc: loc.clone(),
        });
        Ok(Some(Expr::Closure {
            fn_name: self.install_helper(helper.function),
            captures: vec![],
            r#type: Type::Func {
                params,
                ret: Box::new(Type::Dyn),
                rest: false,
            },
            loc,
        }))
    }

    fn module_namespace(&mut self, node: Node) -> bool {
        if self.commonjs_import(node).is_some() {
            return false;
        }
        if node.kind() != SyntaxKind::Identifier {
            return false;
        }
        let symbol = self.checker.get_symbol_at_location(node, false);
        if symbol.0 == 0
            || !self
                .checker
                .sym(symbol)
                .flags
                .intersects(SymbolFlags::ALIAS)
        {
            return false;
        }
        if self.commonjs.local_symbols.contains(&symbol.0) {
            return false;
        }
        let target = self.checker.get_aliased_symbol(symbol);
        if target.0 == 0 {
            return false;
        }
        let declaration = self.checker.sym(target).value_declaration;
        !declaration.is_nil() && declaration.kind() == SyntaxKind::SourceFile
    }

    /// Node descriptor operations whose JavaScript arguments stay erased:
    /// callback forms of `open/write/close/fsync/mkdir`, plus `writeSync`
    /// with string or dynamic data and `fsyncSync`.
    fn fs_descriptor_transport(
        &mut self,
        node: Node,
        member: &str,
    ) -> Result<Option<Expr>, String> {
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        let ir = match member {
            "open" | "write" | "close" | "fsync" | "mkdir" | "readFile" | "stat" | "lstat"
                if builtins::source("fs", member).is_none() =>
            {
                match member {
                    "open" => "fs.callbackOpen",
                    "readFile" => "fs.callbackReadFile",
                    // `fs.stat(path, (er, stat) => ...)` (isexe on Windows).
                    "stat" => "fs.callbackStat",
                    "lstat" => "fs.callbackLstat",
                    "write" => "fs.callbackWrite",
                    "close" => "fs.callbackClose",
                    "fsync" => "fs.callbackFsync",
                    _ => "fs.callbackMkdir",
                }
            }
            "writeSync"
                if arguments.len() <= 3
                    && arguments
                        .get(1)
                        .is_some_and(|data| self.ty(*data).ok() != Some(Type::bytes())) =>
            {
                "fs.dynamicWriteSync"
            }
            "fsyncSync" if builtins::source("fs", member).is_none() => "fs.dynamicFsyncSync",
            _ => return Ok(None),
        };
        if arguments
            .iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Err(self.refuse(node, "fs descriptor argument spreads are not ported"));
        }
        let mut elems = Vec::with_capacity(arguments.len());
        let last = arguments.len().saturating_sub(1);
        for (index, argument) in arguments.into_iter().enumerate() {
            let source = primitives::primitive_source(argument);
            let value = if index == last
                && ir.starts_with("fs.callback")
                && parameter_abi::is_javascript(argument)
                && matches!(
                    source.kind(),
                    SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
                )
                && source.parameters().into_iter().all(|parameter| {
                    parameter.dot_dot_dot_token().is_nil() && parameter.initializer().is_nil()
                }) {
                // Node calls `readFile(path, (err, data) => ...)` with only the
                // error on failure, although @types/node declares `data:
                // Buffer`. An inline JavaScript callback receives the
                // transport's erased arguments.
                let params = source.parameters().into_iter().count();
                self.closure(
                    source,
                    Some(Type::Func {
                        rest: false,
                        params: vec![Type::Dyn; params],
                        ret: Box::new(Type::Dyn),
                    }),
                )?
            } else {
                self.expression(argument)?
            };
            elems.push(self.coerce(value, Type::Dyn, argument)?);
        }
        Ok(Some(Expr::LibCall {
            r#fn: ir.into(),
            args: vec![Expr::ArrayLit {
                elems,
                r#type: Type::Array {
                    elem: Box::new(Type::Dyn),
                },
                loc: self.loc(node),
            }],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }

    fn native_call(
        &mut self,
        node: Node,
        module: &'static str,
        member: &str,
    ) -> Result<Expr, String> {
        if node
            .arguments()
            .iter()
            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
            && let Some(module) = builtins::module(module)
            && builtins::source(module, member).is_some_and(|api| {
                api.lowering == builtins::Lowering::Direct && api.operations.len() == 1
            })
            && let Some(callee) = self.native_function_binding_value(node, module, member)?
        {
            // `generateKeyPair_(...args, callback)`: a direct builtin called
            // with spread arguments goes through its function value.
            let callee = self.coerce(callee, Type::Dyn, node.expression())?;
            let values = self.array_spread_elements(
                node,
                node.arguments().into_iter().collect(),
                Type::Array {
                    elem: Box::new(Type::Dyn),
                },
            )?;
            return Ok(Expr::LibCall {
                r#fn: "dyn.callSpread".into(),
                args: vec![callee, values],
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if module == "fs"
            && matches!(member, "statSync" | "lstatSync")
            && let [path, options] = node.arguments().into_iter().collect::<Vec<_>>().as_slice()
            && options.kind() == SyntaxKind::ObjectLiteralExpression
            && {
                let properties = options.properties().into_iter().collect::<Vec<_>>();
                matches!(properties.as_slice(), [property]
                    if property.kind() == SyntaxKind::PropertyAssignment
                        && property.name().text() == "throwIfNoEntry"
                        && property.initializer().kind() == SyntaxKind::FalseKeyword)
            }
        {
            // ssh2-sftp-client's localExists: `fs.statSync(p, { throwIfNoEntry:
            // false })` is the Stats or undefined for a missing path.
            let path = self.expected_expression(*path, Type::String)?;
            let value = Expr::LibCall {
                r#fn: if member == "statSync" {
                    "fs.statSyncNoEntry"
                } else {
                    "fs.lstatSyncNoEntry"
                }
                .into(),
                args: vec![path],
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            // The checker's `Stats | undefined` view keeps member reads on
            // the native Stats ABI.
            return match self.ty(node) {
                Ok(view) if view != Type::Dyn => self.coerce(value, view, node),
                _ => Ok(value),
            };
        }
        if module == "process" && member == "nextTick" {
            // process.nextTick(callback, ...args): arguments evaluate now,
            // the callback runs on the next-tick queue with exactly them.
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if arguments
                .iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
            {
                return Err(self.refuse(node, "process.nextTick argument spreads are not ported"));
            }
            let mut values = Vec::new();
            for argument in &arguments {
                let value = self.expression(*argument)?;
                values.push(self.coerce(value, Type::Dyn, *argument)?);
            }
            let callback = if values.is_empty() {
                Expr::DynFrom {
                    value: Box::new(Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: self.loc(node),
                    }),
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                }
            } else {
                values.remove(0)
            };
            return Ok(Expr::LibCall {
                r#fn: "process.nextTick".into(),
                args: vec![
                    callback,
                    Expr::ArrayLit {
                        elems: values,
                        r#type: Type::Array {
                            elem: Box::new(Type::Dyn),
                        },
                        loc: self.loc(node),
                    },
                ],
                r#type: Type::Void,
                loc: self.loc(node),
            });
        }
        if module == "fs"
            && let Some(value) = self.fs_descriptor_transport(node, member)?
        {
            return Ok(value);
        }
        // Process lifecycle and signal handlers have their own runtime hooks.
        // Use the ordinary emitter registry for explicit custom JS events.
        if module == "process"
            && parameter_abi::is_javascript(node)
            && matches!(
                member,
                "on" | "once"
                    | "addListener"
                    | "prependListener"
                    | "prependOnceListener"
                    | "off"
                    | "removeListener"
                    | "emit"
                    | "listenerCount"
            )
            && let Some(event) = node.arguments().into_iter().next()
            && event.kind() == SyntaxKind::StringLiteral
            && !event.text().starts_with("SIG")
            && !matches!(
                event.text(),
                "exit"
                    | "beforeExit"
                    | "uncaughtException"
                    | "uncaughtExceptionMonitor"
                    | "unhandledRejection"
                    | "rejectionHandled"
            )
        {
            self.event_emitter_class(node);
            return Ok(Expr::DynInvoke {
                recv: Box::new(Expr::Intrinsic {
                    name: "global.process".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: self.loc(node.expression()),
                }),
                method: member.into(),
                callee_name: format!("process.{member}"),
                optional: false,
                args: self.dynamic_call_arguments(node)?,
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if module == "stream"
            && member == "call"
            && node.arguments().len() == 1
            && parameter_abi::is_javascript(node)
            && node.arguments().get(0).kind() != SyntaxKind::SpreadElement
        {
            self.event_emitter_class(node);
            return Ok(Expr::LibCall {
                r#fn: "stream.legacyInit".into(),
                args: self.dynamic_call_arguments(node)?,
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if module == "buffer" && builtins::source(module, member).is_none() {
            // The buffer module is a runtime object (safer-buffer copies it):
            // other members, and Object.prototype methods, are ordinary calls
            // on that object.
            let recv = Expr::Intrinsic {
                name: "global.bufferModule".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(node.expression()),
            };
            let args = self.dynamic_call_arguments(node)?;
            return Ok(Expr::DynInvoke {
                recv: Box::new(recv),
                method: member.to_string(),
                callee_name: format!("buffer.{member}"),
                optional: false,
                args,
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if module == "timers"
            && matches!(
                member,
                "setTimeout"
                    | "setInterval"
                    | "clearTimeout"
                    | "clearInterval"
                    | "setImmediate"
                    | "clearImmediate"
            )
            && let Some(value) = self.timer_call_named(node, member)?
        {
            return Ok(value);
        }
        // Maintainer decision (2026-11-29): `node:http2` has no native port;
        // its calls (grpc-js's `http2.connect`) compile, evaluate their
        // arguments, then throw JSR1031 when they run.
        if matches!(module, "http2" | "node:http2") && builtins::source(module, member).is_none() {
            return self.unported_call_when_run(node, &format!("http2.{member}"));
        }
        // Same rule for TLS members without a native port (server-side TLS:
        // raffel's testing mock-proxy-server calls `createSecureContext`);
        // the ported client `tls.connect` keeps its native lowering.
        if module == "tls" && builtins::source(module, member).is_none() {
            return self.unported_call_when_run(node, &format!("tls.{member}"));
        }
        // V8 heap introspection has no native equivalent (Recker's cache
        // memory limits read `process.memoryUsage().heapUsed` and
        // `v8.getHeapStatistics().heap_size_limit`): the calls throw JSR1031
        // when they run instead of reporting invented heap figures.
        if (module == "v8" || (module == "process" && member == "memoryUsage"))
            && builtins::source(module, member).is_none()
        {
            return self.unported_call_when_run(node, &format!("{module}.{member}"));
        }
        // File watching (raffel's mock-server `--watch`: `fs.watch(file, cb)`)
        // needs OS change notifications whose event sequence differs by
        // platform; the calls throw JSR1031 when they run.
        if module == "fs"
            && matches!(member, "watch" | "watchFile" | "unwatchFile")
            && builtins::source(module, member).is_none()
        {
            return self.unported_call_when_run(node, &format!("fs.{member}"));
        }
        let creates_stream = builtins::uses_streams(module, member);
        if !creates_stream
            && builtins::source(module, member).is_none()
            && (self.dynamic_module_call(node, module, member)
                || (module == "fs"
                    && builtins::fs_function(member)
                    && parameter_abi::is_javascript(node)))
        {
            // The call reads the member from the module object, which refuses
            // an export without a native implementation when it runs.
            return Ok(Expr::DynInvoke {
                recv: Box::new(self.native_module_namespace_value(node, module)?),
                method: member.to_string(),
                callee_name: format!("{module}.{member}"),
                optional: false,
                args: self.dynamic_call_arguments(node)?,
                r#type: Type::Dyn,
                loc: self.loc(node),
            });
        }
        if creates_stream {
            self.node_stream_class(node, classes::node_streams::READABLE);
            let value = self.hosted_call(node, module, member)?;
            return self.stream_result(value, node);
        }
        if builtins::util_text_function(module, member) {
            // The text of any number of values, which may come from spreads.
            let values = self.console_values(node)?;
            return Ok(Expr::LibCall {
                r#fn: format!("util.{member}"),
                args: vec![values],
                r#type: Type::String,
                loc: self.loc(node),
            });
        }
        let api = builtins::source(module, member).ok_or_else(|| {
            self.refuse(
                node,
                &format!("native library call '{module}.{member}' is not ported"),
            )
        })?;
        if module == "bun:ffi" && member == "dlopen" {
            return self.bun_ffi_dlopen(node);
        }
        if module == "Bun" && member == "spawn" {
            return self.bun_spawn(node);
        }
        if module == "Bun" && member == "connect" {
            return self.bun_connect(node);
        }
        if module == "tls" && member == "connect" {
            return self.tls_connect(node);
        }
        if module == "module" && member == "createRequire" {
            return self.module_create_require(node);
        }
        if module == "child_process" && member == "spawn" {
            return self.child_spawn(node);
        }
        if module == "dns" && member == "lookup" {
            self.ensure_exception_classes(node)?;
        }
        if module == "Bun" && member == "spawnSync" {
            return self.bun_spawn_sync(node);
        }
        if module == "Bun" && member == "which" {
            return self.bun_which(node);
        }
        if module == "Bun" && member == "write" {
            return self.bun_write(node);
        }
        if module == "Bun" && member == "file" {
            return self.bun_file(node);
        }
        if module == "events" && member == "once" {
            return self.events_once_drain(node);
        }
        if module == "fs/promises" {
            if member == "open"
                && let Some(call) = self.async_numeric_open_call(node)?
            {
                return Ok(call);
            }
            if member == "mkdir" {
                return self.async_directory_call(node);
            }
            if member == "rm" {
                return self.async_remove_call(node);
            }
            if member == "writeFile" {
                return self.async_write_file_call(node);
            }
            if member == "appendFile" {
                return self.async_append_file_call(node);
            }
            if member == "readFile" {
                return self.async_read_file_call(node);
            }
            if member == "readdir" {
                return self.async_read_directory_call(node);
            }
        }
        if module == "net" && member == "createConnection" {
            self.ensure_exception_classes(node)?;
        }
        if module == "crypto" && member == "createPrivateKey" {
            // Dependency JavaScript reaches KeyObjects only on optional paths
            // (the AWS DPoP login provider): those throw JSR1031 when run.
            if parameter_abi::is_javascript(node) {
                return self.unported_call_when_run(node, "a materialized crypto KeyObject");
            }
            return Err(self.refuse(
                node,
                "materialized crypto KeyObject values are not ported; use the supported pkcs8/pem export chain",
            ));
        }
        if module == "process" && member == "kill" {
            let args = node.arguments().into_iter().collect::<Vec<_>>();
            if args.len() != 2
                || args
                    .iter()
                    .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
            {
                return Err(self.refuse(
                    node,
                    "process.kill requires a numeric pid and one represented signal",
                ));
            }
            self.ensure_exception_classes(node)?;
            let pid = self.expected_expression(args[0], Type::F64)?;
            let signal = self.expression(args[1])?;
            let operation = match signal.ty() {
                Type::F64 => "process.killNum",
                Type::String => "process.killNamed",
                _ => {
                    return Err(self.refuse(
                        args[1],
                        "process.kill signal requires a represented number or string",
                    ));
                }
            };
            return Ok(Expr::LibCall {
                r#fn: operation.into(),
                args: vec![pid, signal],
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        if module == "process" && member == "exit" {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            self.ensure_exception_classes(node)?;
            let (operation, args) = match arguments.as_slice() {
                [] => ("process.exitDefault", vec![]),
                [argument] if argument.kind() != SyntaxKind::SpreadElement => {
                    let value = self.expression(*argument)?;
                    let value = if value.ty() == Type::Dyn && parameter_abi::is_javascript(node) {
                        self.coerce(value, Type::F64, *argument)?
                    } else {
                        value
                    };
                    if value.ty() != Type::F64 {
                        return Err(self.refuse(*argument, "process.exit requires a numeric code"));
                    }
                    ("process.exit", vec![value])
                }
                _ => {
                    return Err(
                        self.refuse(node, "process.exit requires zero or one numeric argument")
                    );
                }
            };
            return Ok(Expr::LibCall {
                r#fn: operation.into(),
                args,
                r#type: Type::Void,
                loc: self.loc(node),
            });
        }
        if module == "process" && member == "emitWarning" {
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            self.ensure_exception_classes(node)?;
            if arguments.is_empty()
                || arguments.len() > 4
                || arguments
                    .iter()
                    .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
            {
                let array = Type::Array {
                    elem: Box::new(Type::Dyn),
                };
                let packed = self
                    .rest_method_arguments(node, &[array], true)?
                    .pop()
                    .ok_or_else(|| self.refuse(node, "the call has no argument list"))?;
                let packed = self.coerce(packed, Type::Dyn, node)?;
                let process = Expr::Intrinsic {
                    name: "global.process".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                };
                let key = self.string_literal(member, node);
                let target = self.dynamic_get(node, process.clone(), key);
                return Ok(Expr::DynInvoke {
                    recv: Box::new(target),
                    method: "apply".into(),
                    callee_name: format!("process.{member}"),
                    optional: false,
                    args: vec![process, packed],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                });
            }
            let mut values = arguments
                .iter()
                .map(|argument| {
                    let value = self.expression(*argument)?;
                    self.coerce(value, Type::Dyn, *argument)
                })
                .collect::<Result<Vec<_>, String>>()?;
            while values.len() < 4 {
                values.push(self.coerce(
                    Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: self.loc(node),
                    },
                    Type::Dyn,
                    node,
                )?);
            }
            return Ok(Expr::LibCall {
                r#fn: "process.emitWarning".into(),
                args: values,
                r#type: Type::Void,
                loc: self.loc(node),
            });
        }
        if (module == "fs" && member == "accessSync")
            || (module == "fs/promises" && member == "access")
        {
            let asynchronous = module == "fs/promises";
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            if arguments.is_empty()
                || arguments.len() > 2
                || arguments
                    .iter()
                    .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
            {
                return Err(self.refuse(
                    node,
                    "fs access requires a string path and optional numeric mode",
                ));
            }
            self.ensure_exception_classes(node)?;
            let path = self.expected_expression(arguments[0], Type::String)?;
            let mode = if let Some(mode) = arguments.get(1) {
                self.expected_expression(*mode, Type::F64)?
            } else {
                Expr::NumLit {
                    value: 0.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: self.loc(node),
                }
            };
            return Ok(Expr::LibCall {
                r#fn: if asynchronous {
                    "fs.accessPromise"
                } else {
                    "fs.accessSync"
                }
                .into(),
                args: vec![path, mode],
                r#type: if asynchronous {
                    Type::Promise {
                        inner: Box::new(Type::Void),
                    }
                } else {
                    Type::Void
                },
                loc: self.loc(node),
            });
        }
        if api.lowering == builtins::Lowering::Directory {
            return self.directory_call(node);
        }
        if api.lowering == builtins::Lowering::Copy {
            return self.copy_call(node);
        }
        if api.lowering == builtins::Lowering::Descriptor {
            return self.descriptor_call(node, member);
        }
        if api.lowering == builtins::Lowering::AppendFile {
            return self.append_file_call(node);
        }
        if api.lowering == builtins::Lowering::WriteFile {
            return self.write_file_call(node);
        }
        if api.lowering == builtins::Lowering::Remove {
            return self.remove_call(node);
        }
        if api.lowering == builtins::Lowering::ReadFile {
            return self.read_file_call(node);
        }
        if api.lowering == builtins::Lowering::ReadDirectory {
            return self.read_directory_call(node);
        }
        if api.lowering == builtins::Lowering::Glob {
            return self.glob_call(node);
        }
        if api.lowering == builtins::Lowering::Zlib {
            return self.zlib_call(node, member);
        }
        if module == "fs"
            && matches!(
                member,
                "statSync"
                    | "lstatSync"
                    | "fstatSync"
                    | "fchmodSync"
                    | "writeFileSync"
                    | "copyFileSync"
                    | "linkSync"
                    | "chmodSync"
                    | "unlinkSync"
                    | "renameSync"
            )
        {
            self.ensure_exception_classes(node)?;
        }
        // Evaluate TCP arguments in source order and register the listener
        // before the asynchronous connect can be delivered.
        if module == "net"
            && matches!(member, "connect" | "createConnection")
            && matches!(node.arguments().len(), 2 | 3)
            && node
                .arguments()
                .iter()
                .all(|argument| argument.kind() != SyntaxKind::SpreadElement)
            // createConnection lists the local path overload before TCP.
            // Keep that form separate from the options/listener overload.
            && (if node.arguments().len() == 3 {
                let port = self.checker.get_type_at_location(node.arguments().get(0));
                let host = self.checker.get_type_at_location(node.arguments().get(1));
                self.checker.ty(port).flags.intersects(TypeFlags::NUMBER_LIKE)
                    && self.checker.ty(host).flags.intersects(TypeFlags::STRING_LIKE)
            } else {
                member == "connect"
                    || !matches!(self.ty(node.arguments().get(0)), Ok(Type::String))
            })
            && api.operations.iter().any(|op| op.ir == "net.connectOptions")
        {
            self.ensure_exception_classes(node)?;
            let loc = self.loc(node);
            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
            let (options, listener_node) = if let [port, host, listener] = arguments.as_slice() {
                let mut fields = Vec::new();
                for (key, arg) in [("port", *port), ("host", *host)] {
                    fields.push(ir::DynamicField {
                        key: Expr::StrLit {
                            value: key.into(),
                            r#type: Type::String,
                            loc: self.loc(arg),
                        },
                        value: self.expected_expression(arg, Type::Dyn)?,
                    });
                }
                (
                    Expr::DynObjLit {
                        fields,
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    },
                    *listener,
                )
            } else {
                (
                    self.expected_expression(arguments[0], Type::Dyn)?,
                    arguments[1],
                )
            };
            let listener = self.expression(listener_node)?;
            let listener = self.coerce(listener, Type::Dyn, listener_node)?;
            let mut stmts = Vec::new();
            let options = self.update_temp(options, &mut stmts, arguments[0]);
            let listener = self.update_temp(listener, &mut stmts, listener_node);
            let socket = Expr::LibCall {
                r#fn: "net.connectOptions".into(),
                args: vec![options],
                r#type: Type::Dyn,
                loc: loc.clone(),
            };
            let socket = self.update_temp(socket, &mut stmts, node);
            let event = self.coerce(
                Expr::StrLit {
                    value: "connect".into(),
                    r#type: Type::String,
                    loc: loc.clone(),
                },
                Type::Dyn,
                node,
            )?;
            stmts.push(Stmt::Expression {
                expr: Expr::DynInvoke {
                    recv: Box::new(socket.clone()),
                    method: "once".into(),
                    callee_name: "once".into(),
                    optional: false,
                    args: vec![event, listener],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                },
                loc: loc.clone(),
            });
            return Ok(Expr::Sequence {
                stmts,
                result: Box::new(socket),
                r#type: Type::Dyn,
                loc,
            });
        }
        let selected = if (matches!(module, "net" | "http")
            && member == "createServer"
            && node.arguments().len() == 1)
            || (module == "https" && member == "createServer" && node.arguments().len() == 2)
            || (module == "dns/promises"
                && matches!(member, "resolve4" | "resolve6")
                && node.arguments().len() == 2)
            || (module == "dns" && member == "lookup" && node.arguments().len() == 2)
            || (module == "dns/promises" && member == "lookup" && node.arguments().len() == 1)
            || (module == "net"
                && member == "createConnection"
                && node.arguments().len() == 1
                && !matches!(self.ty(node.arguments().get(0)), Ok(Type::String)))
            || (module == "dgram"
                && member == "createSocket"
                && node.arguments().len() == 1
                && !matches!(self.ty(node.arguments().get(0)), Ok(Type::String)))
            || (module == "readline" && member == "cursorTo" && node.arguments().len() == 3)
            || (module == "util" && member == "deprecate" && node.arguments().len() == 3)
        {
            api.operations.get(1)
        } else {
            api.operations.first()
        };
        let Some(builtin) = selected else {
            return Err(self.refuse(
                node,
                &format!(
                    "native library call '{module}.{member}' reached its special lowering without a callable ABI"
                ),
            ));
        };
        let argument_nodes = node.arguments().into_iter().collect::<Vec<_>>();
        // `join(stagingDir, "node_modules", ...NPM_PACKAGE.split("/"))`
        // (redskilled's npm fetch): a computed string list spreads into the
        // parts array at run time.
        let mut prebuilt_parts = None;
        if api.lowering == builtins::Lowering::PathVariadic
            && argument_nodes.iter().any(|argument| {
                argument.kind() == SyntaxKind::SpreadElement
                    && matches!(
                        self.ty(argument.expression()),
                        Ok(Type::Array { ref elem }) if **elem == Type::String
                    )
                    && {
                        let source = primitives::primitive_source(argument.expression());
                        let literal_tuple = source.kind() == SyntaxKind::ArrayLiteralExpression
                            || (source.kind() == SyntaxKind::Identifier && {
                                let symbol = self.symbol(source);
                                let declaration = if symbol == 0 {
                                    Node::NIL
                                } else {
                                    self.checker
                                        .sym(source_frontend::prelude::SymbolId(symbol))
                                        .value_declaration
                                };
                                !declaration.is_nil()
                                    && declaration.kind() == SyntaxKind::VariableDeclaration
                                    && declaration.parent().flags().intersects(NodeFlags::CONST)
                                    && const_asserted_array(declaration.initializer())
                            });
                        !literal_tuple
                    }
            })
        {
            prebuilt_parts = Some(self.array_spread_elements(
                node,
                argument_nodes.clone(),
                builtins::strings(),
            )?);
        }
        let mut args = if prebuilt_parts.is_some() {
            Vec::new()
        } else if api.lowering == builtins::Lowering::PathVariadic {
            let mut flattened = Vec::new();
            for argument in &argument_nodes {
                if argument.kind() != SyntaxKind::SpreadElement {
                    flattened.push(self.expected_expression(*argument, Type::String)?);
                    continue;
                }
                let source = primitives::primitive_source(argument.expression());
                let literal = if source.kind() == SyntaxKind::ArrayLiteralExpression {
                    source
                } else if source.kind() == SyntaxKind::Identifier {
                    let symbol = self.symbol(source);
                    let declaration = self
                        .checker
                        .sym(source_frontend::prelude::SymbolId(symbol))
                        .value_declaration;
                    if declaration.is_nil()
                        || declaration.kind() != SyntaxKind::VariableDeclaration
                        || !declaration.parent().flags().intersects(NodeFlags::CONST)
                        // A `const` binding still holds a mutable array; only an
                        // `as const` tuple has fixed elements to inline.
                        || !const_asserted_array(declaration.initializer())
                    {
                        return Err(self.refuse(
                            *argument,
                            "path argument spread requires an immutable string tuple",
                        ));
                    }
                    let initializer = declaration.initializer();
                    if initializer.is_nil() {
                        Node::NIL
                    } else {
                        primitives::primitive_source(initializer)
                    }
                } else {
                    Node::NIL
                };
                // A nil node has no kind (reading it panics in the checker's AST).
                if literal.is_nil()
                    || literal.kind() != SyntaxKind::ArrayLiteralExpression
                    || literal.elements().into_iter().any(|element| {
                        !matches!(
                            element.kind(),
                            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
                        )
                    })
                {
                    return Err(self.refuse(
                        *argument,
                        "path argument spread requires a literal immutable string tuple",
                    ));
                }
                for element in literal.elements() {
                    flattened.push(self.expected_expression(element, Type::String)?);
                }
            }
            flattened
        } else {
            argument_nodes
                .iter()
                .enumerate()
                .map(|(index, arg)| {
                    if api.lowering == builtins::Lowering::Direct {
                        if module == "url" && member == "fileURLToPath" && index == 0 {
                            let checked = self.checker.get_type_at_location(*arg);
                            if self.standard_url_type(checked) {
                                let url = self.expression(*arg)?;
                                return Ok(Expr::ToString {
                                    operand: Box::new(self.coerce(url, Type::Dyn, *arg)?),
                                    r#type: Type::String,
                                    loc: self.loc(*arg),
                                });
                            }
                        }
                        if let Some(expected) = builtin.args.get(index) {
                            self.expected_expression(*arg, expected.clone())
                        } else {
                            self.expression(*arg)
                        }
                    } else {
                        self.expression(*arg)
                    }
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        if let Some(parts) = prebuilt_parts {
            args = vec![parts];
        } else if api.lowering == builtins::Lowering::PathVariadic {
            if args.iter().any(|arg| arg.ty() != Type::String) {
                return Err(self.refuse(
                    node,
                    &format!(
                        "path arguments must be primitive strings; got {:?}",
                        args.iter().map(Expr::ty).collect::<Vec<_>>()
                    ),
                ));
            }
            args = vec![Expr::ArrayLit {
                elems: args,
                r#type: builtins::strings(),
                loc: self.loc(node),
            }];
        } else if api.lowering == builtins::Lowering::PathBasename && args.len() == 1 {
            args.push(Expr::StrLit {
                value: String::new(),
                r#type: Type::String,
                loc: self.loc(node),
            });
        }
        if module == "net" && member == "connect" {
            self.ensure_exception_classes(node)?;
        }
        if matches!(module, "http" | "https") && member == "request" {
            self.ensure_exception_classes(node)?;
        }
        if api.lowering == builtins::Lowering::Direct
            && args.len() < builtin.args.len()
            && builtin.args[args.len()..].iter().all(|ty| *ty == Type::Dyn)
        {
            // Omitted trailing optional arguments of an erased-ABI builtin
            // (`http.request(url)`, `randomFillSync(buf)`) are undefined.
            while args.len() < builtin.args.len() {
                args.push(self.coerce(
                    Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc: self.loc(node),
                    },
                    Type::Dyn,
                    node,
                )?);
            }
        }
        if api.lowering != builtins::Lowering::PathVariadic {
            // A declared scalar result can keep a wider owning ABI (for
            // example `string | undefined` after absence planning). When the
            // checker proves the exact scalar, check it at the library call.
            for (index, argument) in argument_nodes.iter().enumerate() {
                let (Some(arg), Some(expected)) = (args.get(index), builtin.args.get(index)) else {
                    continue;
                };
                // An erased byte argument (`isUtf8(chunk)` in JavaScript) is
                // checked as the native byte view, rejecting other values.
                let erased_bytes = arg.ty() == Type::Dyn && *expected == Type::bytes();
                let erased_path = parameter_abi::is_javascript(node)
                    && matches!(module, "path" | "path/win32" | "path/posix")
                    && *expected == Type::String
                    && matches!(arg.ty(), Type::Dyn | Type::Union { .. });
                if !erased_bytes
                    && !erased_path
                    && (arg.ty() == *expected
                        || !matches!(expected, Type::String | Type::F64 | Type::Bool)
                        || !matches!(arg.ty(), Type::Union { .. } | Type::Dyn)
                        || self.ty(*argument).ok().as_ref() != Some(expected))
                {
                    continue;
                }
                let value = self.coerce(args[index].clone(), Type::Dyn, *argument)?;
                args[index] = Expr::DynCheck {
                    value: Box::new(value),
                    r#type: expected.clone(),
                    loc: self.loc(*argument),
                };
            }
        }
        if args.len() != builtin.args.len()
            || args
                .iter()
                .zip(&builtin.args)
                .any(|(arg, expected)| arg.ty() != *expected)
        {
            return Err(self.refuse(
                node,
                &format!(
                    "native library overload is not ported: {module}.{member} received {:?}, expected {:?}",
                    args.iter()
                        .map(|arg| self.contextual_type_description(&arg.ty()))
                        .collect::<Vec<_>>(),
                    builtin
                        .args
                        .iter()
                        .map(|ty| self.contextual_type_description(ty))
                        .collect::<Vec<_>>()
                ),
            ));
        }
        Ok(Expr::LibCall {
            r#fn: builtin.ir.into(),
            args,
            r#type: builtin.result.clone(),
            loc: self.loc(node),
        })
    }

    /// Whether a declaration gives `symbol` an identity. Every name that the
    /// checker cannot resolve, such as an export of a module without types,
    /// shares one symbol that has no declaration.
    fn declared_symbol(&self, symbol: u32) -> bool {
        symbol != 0
            && !self
                .checker
                .sym(source_frontend::prelude::SymbolId(symbol))
                .declarations
                .is_empty()
    }

    fn native_symbol(&mut self, node: Node) -> u32 {
        let local = self.checker.get_symbol_at_location(node, false).0;
        if self.native_local_symbols.contains(&local) {
            local
        } else {
            self.symbol(node)
        }
    }

    fn symbol(&mut self, node: Node) -> u32 {
        if node.is_nil()
            || matches!(
                node.kind(),
                SyntaxKind::ObjectBindingPattern | SyntaxKind::ArrayBindingPattern
            )
        {
            return 0;
        }
        let mut symbol = if !node.parent().is_nil()
            && node.parent().kind() == SyntaxKind::ShorthandPropertyAssignment
        {
            self.checker
                .get_shorthand_assignment_value_symbol(node.parent())
        } else {
            self.checker.get_symbol_at_location(node, false)
        };
        if let Some(target) = self.default_aliases.get(&symbol.0) {
            return *target;
        }
        if self.commonjs.local_symbols.contains(&symbol.0)
            && node.kind() == SyntaxKind::Identifier
            && let Some(local) = self.commonjs_lexical_symbol(node)
        {
            symbol = local;
        }
        if symbol.0 != 0
            && !self.commonjs.local_symbols.contains(&symbol.0)
            && self
                .checker
                .sym(symbol)
                .flags
                .intersects(SymbolFlags::ALIAS)
        {
            symbol = self.checker.get_aliased_symbol(symbol);
        }
        symbol.0
    }

    fn function_constructor_method_return(&mut self, node: Node) -> Option<Type> {
        if !parameter_abi::is_javascript(node)
            || !matches!(
                node.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
            )
            || node.body().statements().len() != 1
        {
            return None;
        }
        let statement = node.body().statements().get(0);
        if statement.kind() != SyntaxKind::ReturnStatement || statement.expression().is_nil() {
            return None;
        }
        let value = primitives::primitive_source(statement.expression());
        if value.kind() != SyntaxKind::NewExpression
            || !self.standard_function_constructor_origin(value.expression(), &mut HashSet::new())
        {
            return None;
        }
        Some(Type::Func {
            rest: true,
            params: vec![Type::Array {
                elem: Box::new(Type::Dyn),
            }],
            ret: Box::new(Type::Dyn),
        })
    }

    fn planned_javascript_method_return(&mut self, node: Node, ordinal: usize) -> Option<Type> {
        if let Some(result) = self.function_constructor_method_return(node) {
            return Some(result);
        }
        if !parameter_abi::is_javascript(node)
            || !matches!(
                node.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
            )
            || node.body().statements().len() != 1
        {
            return None;
        }
        let statement = node.body().statements().get(0);
        if statement.kind() != SyntaxKind::ReturnStatement || statement.expression().is_nil() {
            return None;
        }
        let value = receivers::reference_node(statement.expression());
        if value.kind() == SyntaxKind::PropertyAccessExpression
            && value.expression().kind() == SyntaxKind::ThisKeyword
            && let Some(class_name) = self.classes.definition_name_at(ordinal, node.parent())
        {
            let field = value.name().text();
            let ty = self.field_type(&class_name, field)?;
            if self.classes.guaranteed_string_presence(&class_name, field)
                && let Type::Union { union_id } = &ty
            {
                let present = self.unions[*union_id]
                    .arms
                    .iter()
                    .filter(|arm| !matches!(arm, Type::Null | Type::Undefined | Type::Void))
                    .cloned()
                    .collect::<Vec<_>>();
                if let [present] = present.as_slice() {
                    return Some(present.clone());
                }
            }
            return Some(ty);
        }
        self.planned_argument_type(value)
    }

    fn function_signature(&mut self, node: Node, ordinal: usize) -> Result<Signature, String> {
        if node.body().is_nil() && !node.modifier_flags().intersects(ModifierFlags::ABSTRACT) {
            return Err(self.refuse(node, "function declaration requires an executable body"));
        }
        let mut declared = self.declared(node).cloned();
        let parameters = receivers::parameters(node);
        if parameter_abi::is_javascript(node)
            && let Some(hint) = declared.as_mut()
            && !hint.rest
            && hint.params.len() < parameters.len()
        {
            // Overload declarations commonly omit trailing implementation
            // slots used to disambiguate the public call forms. JavaScript
            // still receives those slots as undefined when callers omit them.
            hint.params.resize(parameters.len(), Some(Type::Dyn));
        }
        let rest = node
            .parameters()
            .iter()
            .last()
            .is_some_and(|p| !p.dot_dot_dot_token().is_nil());
        let public_type = declared
            .as_ref()
            .and_then(|hint| hint.value_type.clone().or_else(|| hint.function_type()));
        if std::env::var_os("JS_RUST_TRACE_FUNCTION_SIGNATURE").is_some()
            && matches!(
                node.name().text(),
                "_gt" | "gt" | "_gte" | "gte" | "combine" | "issue"
            )
        {
            eprintln!(
                "js-rust: function signature {}:{}..{} name={} declared={declared:?} public={public_type:?}",
                self.file,
                node.pos(),
                node.end(),
                node.name().text(),
            );
        }
        let unpack_rest = parameter_abi::is_javascript(node)
            && (!rest || parameters.len() > 1)
            && public_type.as_ref().is_some_and(parameters::erased_rest)
            || parameters::arguments_reference(node).is_some()
            || self.js_unpacked_rest_methods.contains(&node);
        let generic_rest = rest && !node.type_parameters().is_empty();
        if generic_rest && (unpack_rest || !self.optional_generic_rest(node, &parameters)) {
            return Err(self.refuse(node, "generic source rest parameters are not ported"));
        }
        if rest
            && node.kind() == SyntaxKind::MethodDeclaration
            && !node.modifier_flags().intersects(ModifierFlags::STATIC)
            && matches!(
                node.name().kind(),
                SyntaxKind::PrivateIdentifier | SyntaxKind::ComputedPropertyName
            )
        {
            return Err(self.refuse(
                node,
                "array-rest private and computed instance methods are not ported",
            ));
        }
        if let Some(hint) = &declared {
            if !unpack_rest && hint.rest != rest {
                return Err(self.refuse(
                    node,
                    "public JavaScript contract/implementation rest ABI differs",
                ));
            }
            if let Some(reason) = &hint.reason {
                return Err(self.refuse(node, reason));
            }
            if !unpack_rest
                && hint.params.len() != parameters.len()
                && !(parameter_abi::is_javascript(node)
                    && !rest
                    && !hint.rest
                    && hint.params.len() > parameters.len())
            {
                return Err(self.refuse(
                    node,
                    "public JavaScript contract/implementation arity differs",
                ));
            }
        }
        let mut params = Vec::new();
        for (index, param) in parameters.iter().copied().enumerate() {
            if !matches!(
                param.name().kind(),
                SyntaxKind::Identifier
                    | SyntaxKind::ObjectBindingPattern
                    | SyntaxKind::ArrayBindingPattern
            ) || (!param.dot_dot_dot_token().is_nil() && index + 1 != parameters.len())
            {
                return Err(self.refuse(
                    param,
                    "native parameters require identifiers or flat object patterns with a terminal array-rest slot",
                ));
            }
            if unpack_rest {
                continue;
            }
            let declared_parameter = declared
                .as_ref()
                .and_then(|hint| hint.params.get(index))
                .and_then(|ty| ty.as_ref());
            if parameter_abi::is_javascript(param)
                && param.name().kind() == SyntaxKind::Identifier
                // A paired declaration owns the public ABI. In particular an
                // erased public slot is invariant: specializing it from the
                // first call would split aliases/reexports when a later call
                // transports another JavaScript value kind.
                && declared_parameter.is_none()
            {
                let symbol = self.parameter_symbol(param);
                if self
                    .js_parameter_types
                    .get(&symbol)
                    .is_none_or(|ty| *ty == Type::Dyn)
                {
                    let _ = self.late_parameter_type(param);
                }
            }
            let ty = if generic_rest {
                Type::Array {
                    elem: Box::new(Type::Dyn),
                }
            } else if let Some(hint) = &declared {
                let symbol = self.parameter_symbol(param);
                let published = hint.params[index].clone();
                if self.js_parameter_types.get(&symbol) == Some(&Type::Dyn) {
                    Type::Dyn
                } else {
                    match published {
                        Some(Type::Dyn) => Type::Dyn,
                        Some(published) => self
                            .js_parameter_types
                            .get(&symbol)
                            .cloned()
                            .and_then(|planned| {
                                self.synchronous_iterable_argument(planned, &published)
                            })
                            .unwrap_or(published),
                        // A slot the declarations leave unrepresented (or
                        // disagree on, zod v3's `addIssueToContext(ctx, ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¦)`)
                        // is the JavaScript function's own dynamic slot.
                        None => self
                            .js_parameter_types
                            .get(&symbol)
                            .cloned()
                            .unwrap_or(Type::Dyn),
                    }
                }
            } else if matches!(
                param.name().kind(),
                SyntaxKind::ObjectBindingPattern | SyntaxKind::ArrayBindingPattern
            ) && parameter_abi::is_javascript(param)
                && (param.type_().is_nil() || self.js_dynamic_patterns.contains(&param))
            {
                Type::Dyn
            } else {
                match self.storage_type(param.name()) {
                    Ok(ty) => ty,
                    // `emit<K>(name: K, event: Payloads[K])`: a parameter typed
                    // by a type parameter, indexed access or conditional type
                    // carries the live value.
                    Err(error) => {
                        let checked = self.checker.get_type_at_location(param.name());
                        if self.checker.ty(checked).flags.intersects(
                            TypeFlags::TYPE_PARAMETER
                                | TypeFlags::INDEXED_ACCESS
                                | TypeFlags::CONDITIONAL,
                        ) {
                            Type::Dyn
                        } else {
                            return Err(error);
                        }
                    }
                }
            };
            let ty = if parameter_abi::is_javascript(param)
                && matches!(ty, Type::String | Type::Bool | Type::F64)
                && param.name().kind() == SyntaxKind::Identifier
                && param.type_().is_nil()
                && self.parameter_has_array_view(param)
            {
                let symbol = self.parameter_symbol(param);
                self.js_parameter_types.insert(symbol, Type::Dyn);
                Type::Dyn
            } else {
                ty
            };
            // `callback = null` inside a JavaScript implementation whose
            // published declaration types the slot (undici's connect): the
            // local slot also holds null, so its ABI gains a null arm.
            let ty = if parameter_abi::is_javascript(param)
                && param.name().kind() == SyntaxKind::Identifier
                && !matches!(ty, Type::Dyn | Type::Null)
                && {
                    let symbol = self.parameter_symbol(param);
                    self.parameter_assigned_null(param, symbol)
                } {
                let mut arms = match &ty {
                    Type::Union { union_id } => self.unions[*union_id].arms.clone(),
                    other => vec![other.clone()],
                };
                if arms.contains(&Type::Null) {
                    ty
                } else {
                    arms.push(Type::Null);
                    self.intern_union(arms).ok_or_else(|| {
                        self.refuse(param, "null-assigned parameter has no native union ABI")
                    })?
                }
            } else {
                ty
            };
            let ty = if declared
                .as_ref()
                .and_then(|hint| hint.optional.get(index))
                .copied()
                .unwrap_or(false)
                && !self.optional_storage(&ty)
            {
                self.intern_union(vec![ty, Type::Undefined])
                    .ok_or_else(|| {
                        self.refuse(
                            param,
                            "optional declaration parameter has no native union ABI",
                        )
                    })?
            } else {
                ty
            };
            let ty = if !param.dot_dot_dot_token().is_nil()
                && matches!(&ty, Type::Record { shape_id } if self.records[*shape_id].tuple)
                && !param.type_().is_nil()
                && param.type_().kind() == SyntaxKind::TypeReference
                && param.type_().type_name().text() == "Parameters"
            {
                // A rest parameter receives a JavaScript arguments array even
                // when Parameters<F> gives it a fixed TypeScript tuple view.
                Type::Array {
                    elem: Box::new(Type::Dyn),
                }
            } else {
                ty
            };
            if !param.dot_dot_dot_token().is_nil() && !matches!(ty, Type::Array { .. }) {
                return Err(self.refuse(
                    param,
                    &format!("rest parameter needs a native array ABI (got {ty:?})"),
                ));
            }
            params.push(Param {
                local_id: format!("p{index}"),
                name: if param.name().kind() == SyntaxKind::Identifier {
                    param.name().text().into()
                } else {
                    format!("binding{index}")
                },
                r#type: self.parameter_type(param, ty)?,
            });
        }
        if !unpack_rest
            && !rest
            && parameter_abi::is_javascript(node)
            && let Some(hint) = &declared
        {
            for index in parameters.len()..hint.params.len() {
                // JavaScript evaluates all supplied arguments even when the
                // implementation has no corresponding formal parameter.
                params.push(Param {
                    local_id: format!("p{index}"),
                    name: format!("unused_argument{index}"),
                    r#type: Type::Dyn,
                });
            }
        }
        if unpack_rest {
            params.push(Param {
                local_id: "p0".into(),
                name: "arguments".into(),
                r#type: Type::Array {
                    elem: Box::new(Type::Dyn),
                },
            });
        }
        let erase_private_result = declared.is_none()
            && node.asterisk_token().is_nil()
            && (self.file.ends_with(".js")
                || self.file.ends_with(".mjs")
                || self.file.ends_with(".cjs"))
            && params.iter().any(|p| p.r#type == Type::Dyn);
        let mut body_returns = Vec::new();
        if parameter_abi::is_javascript(node) && node.asterisk_token().is_nil() {
            parameter_abi::collect_returns(node.body(), &mut body_returns);
            if node.kind() == SyntaxKind::FunctionDeclaration
                && let Some(hint) = &declared
            {
                self.validate_declared_body(node, hint, &body_returns)?;
            }
        }
        let has_value_return = body_returns
            .iter()
            .copied()
            .any(|expression| !expression.is_nil());
        let method_void = if !has_value_return
            && matches!(
                node.kind(),
                SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
            )
            && declared.is_none()
        {
            let signature = self.checker.get_signature_from_declaration(node);
            let result = self.checker.get_return_type_of_signature(signature);
            self.checker
                .ty(result)
                .flags
                .intersects(TypeFlags::VOID | TypeFlags::NEVER)
        } else {
            false
        };
        let mut return_type = if generic_rest {
            Type::Dyn
        } else if method_void {
            Type::Void
        } else if erase_private_result {
            Type::Dyn
        } else if unpack_rest && let Some(Type::Func { ret, .. }) = public_type {
            *ret
        } else if let Some(hint) = declared {
            let public = hint.ret.ok_or_else(|| {
                self.refuse(
                    node,
                    "public JavaScript return type has no native representation",
                )
            })?;
            let function_constructor = self.function_constructor_method_return(node);
            let public = if let Some(function_constructor) = function_constructor {
                function_constructor
            } else if public == Type::Dyn {
                self.planned_javascript_method_return(node, ordinal)
                    .unwrap_or(public)
            } else {
                public
            };
            self.concrete_array_iterable_return(node, &public)
                .unwrap_or(public)
        } else {
            let sig = self.checker.get_signature_from_declaration(node);
            let ret = self.checker.get_return_type_of_signature(sig);
            let flags = self.checker.ty(ret).flags;
            // A JavaScript body that returns a value is not `void` even
            // when inference says so (tuiuiu's `readTerminalFocus()`
            // returns a signal getter typed through a reduced array).
            self.type_id(ret)
                .filter(|ty| !matches!(ty, Type::Null | Type::Undefined))
                .filter(|ty| {
                    !(*ty == Type::Void && has_value_return && parameter_abi::is_javascript(node))
                })
                .or_else(|| self.precise_stats_return(node))
                .or_else(|| self.planned_javascript_method_return(node, ordinal))
                .or_else(|| {
                    (!has_value_return && flags.intersects(TypeFlags::VOID | TypeFlags::NEVER))
                        .then_some(Type::Void)
                })
                .or_else(|| {
                    if !flags.intersects(TypeFlags::UNION) {
                        return None;
                    }
                    let arms = self.checker.ty(ret).types();
                    let class_arms = arms
                        .iter()
                        .filter(|arm| {
                            let symbol = self.checker.ty(**arm).symbol();
                            symbol.0 != 0
                                && self
                                    .checker
                                    .sym(symbol)
                                    .flags
                                    .intersects(SymbolFlags::CLASS)
                        })
                        .count();
                    (class_arms == 1
                        && arms.iter().all(|arm| {
                            let checked = self.checker.ty(*arm);
                            checked
                                .flags
                                .intersects(TypeFlags::NULL | TypeFlags::UNDEFINED)
                                || {
                                    let symbol = checked.symbol();
                                    symbol.0 != 0
                                        && self
                                            .checker
                                            .sym(symbol)
                                            .flags
                                            .intersects(SymbolFlags::CLASS)
                                }
                        }))
                    .then_some(Type::Dyn)
                })
                // Generic TypeScript bodies have one runtime implementation
                // for every instantiation. When their mapped/conditional
                // result has no single closed layout, retain the owning value
                // and let each concrete call site install its checked view.
                .or_else(|| (!node.type_parameters().is_empty()).then_some(Type::Dyn))
                // JavaScript dependencies frequently expose nominal Node/Bun
                // handles whose implementation files have no representable
                // structural return type. Keep the private value erased; the
                // first supported member operation supplies its native brand.
                .or_else(|| parameter_abi::is_javascript(node).then_some(Type::Dyn))
                .ok_or_else(|| {
                    let class_arms = flags.intersects(TypeFlags::UNION)
                        && self
                            .checker
                            .ty(ret)
                            .types()
                            .iter()
                            .filter(|arm| {
                                let symbol = self.checker.ty(**arm).symbol();
                                symbol.0 != 0
                                    && self
                                        .checker
                                        .sym(symbol)
                                        .flags
                                        .intersects(SymbolFlags::CLASS)
                            })
                            .count()
                            > 1;
                    let reason = if class_arms {
                        "function return union of class instances needs a shared identity contract"
                    } else {
                        "function return type is not ported"
                    };
                    self.refuse(node, reason)
                })?
        };
        if parameter_abi::is_javascript(node) && node.asterisk_token().is_nil() {
            // Make the published ABI agree with the implementation at the
            // point where the signature is created. Pre-planning can see a
            // different symbol through inherited declarations, aliases or
            // CommonJS pairing, and therefore cannot be the sole authority.
            let implementation_result = if node.modifier_flags().intersects(ModifierFlags::ASYNC) {
                match &return_type {
                    Type::Promise { inner } => inner.as_ref(),
                    _ => &return_type,
                }
            } else {
                &return_type
            };
            if body_returns.iter().copied().any(|expression| {
                if expression.is_nil() {
                    return false;
                }
                // Prefer the native planner's view. TypeScript can report the
                // inherited public result for a JavaScript method call even
                // when lowering the concrete implementation yields a Promise
                // or another owning value.
                let actual = self
                    .planned_argument_type(expression)
                    .or_else(|| self.ty(expression).ok())
                    .or_else(|| {
                        let checked = self.checker.get_type_at_location(expression);
                        self.type_id(checked)
                    });
                actual.is_some_and(|actual| {
                    !self.contextual_result_compatible(&actual, implementation_result)
                })
            }) {
                return_type = Type::Dyn;
            }
        }
        self.validate_record_parameter_return(node, &return_type)?;
        if self.asserted_list_has_non_array_return(node, &return_type) {
            // An assertion on a union does not check the active arm. Keep
            // the value until a consumer actually needs an array operation.
            return_type = Type::Dyn;
        }
        // Erasing a private JavaScript result must not erase the async
        // container itself. Callers and the lowering pipeline still need the
        // Promise identity and scheduling contract even when its payload is
        // only dynamically represented.
        let return_type = if node.modifier_flags().intersects(ModifierFlags::ASYNC)
            && node.asterisk_token().is_nil()
            && return_type == Type::Dyn
        {
            Type::Promise {
                inner: Box::new(Type::Dyn),
            }
        } else {
            return_type
        };
        let symbol = if node.name().is_nil() {
            // `export default function () {}` is the one legal anonymous
            // function declaration. The module owns its default symbol even
            // though there is no lexical name node.
            node.symbol().0
        } else {
            self.symbol(node.name())
        };
        if symbol == 0 {
            return Err(self.refuse(node, "function declaration has no resolved native symbol"));
        }
        let mut dynamic_json_returns = Vec::new();
        if params.iter().any(|param| param.r#type == Type::Dyn)
            && node.asterisk_token().is_nil()
            && !node.body().is_nil()
        {
            parameter_abi::collect_returns(node.body(), &mut dynamic_json_returns);
        }
        let returns_owning_json = dynamic_json_returns
            .into_iter()
            .any(|value| !value.is_nil() && self.json_stringify_result(value));
        let return_type = if self.nominal_return_functions.contains(&symbol)
            || returns_owning_json
            || (return_type == Type::Bool && self.returns_dynamic_operand(node))
        {
            match return_type {
                Type::Promise { .. } => Type::Promise {
                    inner: Box::new(Type::Dyn),
                },
                _ => Type::Dyn,
            }
        } else {
            return_type
        };
        let returns_null =
            parameter_abi::is_javascript(node) && self.function_absence_kinds(node).0;
        let returns_absence = self.absence_returns.contains(&symbol)
            || (parameter_abi::is_javascript(node) && self.function_may_return_absent(node))
            || (matches!(return_type, Type::F64 | Type::String | Type::Bool)
                && self.returns_variable_tuple_slot(node))
            || returns_null;
        let return_type =
            if returns_absence && matches!(return_type, Type::F64 | Type::String | Type::Bool) {
                self.undefined_storage_type(return_type, node)?
            } else {
                return_type
            };
        let return_type = if returns_absence
            && node.asterisk_token().is_nil()
            && !node.modifier_flags().intersects(ModifierFlags::ASYNC)
            && !self.presence_storage(&return_type)
            && !matches!(return_type, Type::Dyn | Type::Void)
            && !matches!(return_type, Type::F64 | Type::String | Type::Bool)
        {
            let (returns_null, returns_undefined) = self.function_absence_kinds(node);
            if returns_null {
                // Unchecked JavaScript often reports only the successful
                // object arm even when the body explicitly returns null. A
                // structural Record | null union can recursively feed generic
                // map/filter contextualization; NativeValue is the stable
                // owning envelope for this private mixed result.
                Type::Dyn
            } else {
                let mut arms = vec![return_type.clone()];
                if returns_undefined || !returns_null {
                    arms.push(Type::Undefined);
                }
                self.intern_union(arms).ok_or_else(|| {
                    self.refuse(node, "function absence has no owning native return ABI")
                })?
            }
        } else {
            return_type
        };
        let return_type = if matches!(&return_type, Type::Promise { inner } if **inner == Type::Dyn)
            && node.asterisk_token().is_nil()
        {
            self.cached_namespace_result(node).unwrap_or(return_type)
        } else {
            return_type
        };
        let is_generator = !node.asterisk_token().is_nil();
        // JavaScript declaration inventories may expose an erased public value
        // contract even though the checker retained the concrete Generator
        // channels on the implementation signature. Continuation lowering
        // needs those channels; keeping the whole function as Dyn would lose
        // both resume and yielded-value ABIs.
        let return_type = if is_generator && return_type == Type::Dyn {
            let signature = self.checker.get_signature_from_declaration(node);
            let checker_return = self.checker.get_return_type_of_signature(signature);
            self.generator_type(checker_return)
                .unwrap_or_else(|| Self::unknown_generator(node))
        } else {
            return_type
        };
        let return_type = if is_generator && parameter_abi::is_javascript(node) {
            match return_type {
                Type::Generator {
                    r#async,
                    return_type,
                    next_type,
                    ..
                } => Type::Generator {
                    r#async,
                    yield_type: Box::new(Type::Dyn),
                    return_type,
                    next_type,
                },
                other => other,
            }
        } else {
            return_type
        };
        let generator = match (is_generator, &return_type) {
            (
                true,
                Type::Generator {
                    r#async,
                    yield_type,
                    next_type,
                    ..
                },
            ) if *r#async == node.modifier_flags().intersects(ModifierFlags::ASYNC) => {
                Some(ir::GeneratorChannels {
                    yield_type: (**yield_type).clone(),
                    next_type: (**next_type).clone(),
                })
            }
            (true, ty) => {
                return Err(self.refuse(
                    node,
                    &format!("generator channels have no native representation: {ty:?}"),
                ));
            }
            (false, _) => None,
        };
        Ok(Signature {
            is_async: node.modifier_flags().intersects(ModifierFlags::ASYNC),
            generator,
            rest: rest || unpack_rest,
            node,
            file: self.file.clone(),
            name: format!("f{ordinal}"),
            params,
            return_type,
        })
    }

    fn asserted_list_has_non_array_return(&mut self, node: Node, result: &Type) -> bool {
        let list = |ty: &Type| matches!(ty, Type::Array { elem } if **elem == Type::Dyn);
        if node.kind() != SyntaxKind::FunctionDeclaration
            || node.body().is_nil()
            || !node.asterisk_token().is_nil()
            || node.modifier_flags().intersects(ModifierFlags::ASYNC)
            || parameter_abi::is_javascript(node)
        {
            return false;
        }
        if !list(result)
            && !matches!(result, Type::Union { union_id } if {
                let arms = &self.unions[*union_id].arms;
                arms.iter().any(list)
                    && arms.iter().all(|arm| list(arm) || matches!(arm, Type::Undefined | Type::Null))
            })
        {
            return false;
        }
        let mut returns = Vec::new();
        parameter_abi::collect_returns(node.body(), &mut returns);
        returns.into_iter().any(|value| {
            if value.is_nil()
                || !matches!(
                    value.kind(),
                    SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression
                )
                || value.expression().kind() != SyntaxKind::Identifier
                || !self.ty(value).as_ref().is_ok_and(list)
            {
                return false;
            }
            let Ok(Type::Union { union_id }) = self.ty(value.expression()) else {
                return false;
            };
            let arms = &self.unions[union_id].arms;
            arms.iter().any(|arm| matches!(arm, Type::Array { .. }))
                && arms.iter().any(|arm| !matches!(arm, Type::Array { .. }))
        })
    }

    fn concrete_array_iterable_return(&mut self, node: Node, public: &Type) -> Option<Type> {
        let Type::Generator {
            r#async: false,
            yield_type,
            ..
        } = public
        else {
            return None;
        };
        if !parameter_abi::is_javascript(node) || !node.asterisk_token().is_nil() {
            return None;
        }
        fn collect(node: Node, root: Node, returns: &mut Vec<Node>) {
            node.for_each_child(&mut |child: Node| {
                if child.kind() == SyntaxKind::ReturnStatement {
                    if !child.expression().is_nil() {
                        returns.push(child.expression());
                    }
                } else if child == root
                    || !matches!(
                        child.kind(),
                        SyntaxKind::FunctionDeclaration
                            | SyntaxKind::FunctionExpression
                            | SyntaxKind::ArrowFunction
                            | SyntaxKind::MethodDeclaration
                            | SyntaxKind::ClassDeclaration
                            | SyntaxKind::ClassExpression
                    )
                {
                    collect(child, root, returns);
                }
                false
            });
        }
        let mut returns = Vec::new();
        collect(node.body(), node.body(), &mut returns);
        let mut concrete = None;
        for value in returns {
            let inferred = self.ty(value).ok()?;
            let elem = match inferred {
                Type::Array { elem }
                    if *elem == **yield_type || *elem == Type::Dyn || **yield_type == Type::Dyn =>
                {
                    yield_type.clone()
                }
                Type::Record { shape_id }
                    if self.records[shape_id].tuple
                        && self.records[shape_id]
                            .fields
                            .iter()
                            .all(|field| field.r#type == **yield_type) =>
                {
                    yield_type.clone()
                }
                _ if primitives::primitive_source(value).kind()
                    == SyntaxKind::ArrayLiteralExpression
                    && primitives::primitive_source(value)
                        .elements()
                        .into_iter()
                        .all(|element| {
                            element.kind() != SyntaxKind::SpreadElement
                                && self.ty(element).ok().as_ref() == Some(yield_type.as_ref())
                        }) =>
                {
                    yield_type.clone()
                }
                _ => return None,
            };
            let array = Type::Array { elem };
            if concrete.as_ref().is_some_and(|previous| *previous != array) {
                return None;
            }
            concrete = Some(array);
        }
        concrete
    }

    fn lower_function(&mut self, signature: Signature) -> Result<Function, String> {
        self.file = signature.file;
        if std::env::var_os("JS_RUST_TRACE_FUNCTIONS").is_some() {
            eprintln!(
                "js-rust: lowering function {} at {}:{}..{}",
                signature.name,
                self.file,
                signature.node.pos(),
                signature.node.end()
            );
        }
        self.locals.clear();
        self.bindings.clear();
        self.captures.clear();
        self.var_types = self.module_vars.clone();
        let method = matches!(
            signature.node.kind(),
            SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor | SyntaxKind::SetAccessor
        ) && !signature
            .node
            .modifier_flags()
            .intersects(ModifierFlags::STATIC);
        let static_receiver = matches!(
            signature.node.kind(),
            SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
        ) && signature
            .node
            .modifier_flags()
            .intersects(ModifierFlags::STATIC)
            && signature.params.first().is_some_and(|param| {
                param.name == "this" && matches!(param.r#type, Type::Classval { .. })
            });
        for (node, param) in receivers::parameters(signature.node).into_iter().zip(
            signature
                .params
                .iter()
                .skip(usize::from(method || static_receiver)),
        ) {
            if node.name().kind() == SyntaxKind::Identifier {
                let symbol = self.symbol(node.name());
                self.var_types.insert(symbol, param.r#type.clone());
            }
        }
        self.plan_function_local_storage(signature.node)?;
        self.var_types = self.module_vars.clone();
        self.var_defined.clear();
        let body_return = if signature.generator.is_some() {
            let Type::Generator { return_type, .. } = &signature.return_type else {
                unreachable!("represented generator signature")
            };
            (**return_type).clone()
        } else if signature.is_async {
            let Type::Promise { inner } = &signature.return_type else {
                return Err(self.refuse(
                    signature.node,
                    &format!(
                        "async function requires a native Promise result (signature {} returns {:?})",
                        signature.name, signature.return_type
                    ),
                ));
            };
            (**inner).clone()
        } else {
            signature.return_type.clone()
        };
        if signature.is_async {
            self.refuse_thenable(&body_return, signature.node)?;
        }
        self.return_type = Some(body_return.clone());
        self.is_async_function = signature.is_async;
        self.generator = signature.generator.clone();
        self.instance_this = None;
        self.member_captures.clear();
        let own_class = self.bind_static_value_class(&signature.name);
        let mut body = Vec::new();
        if method || static_receiver {
            self.bind_parameter(None, &signature.params[0])?;
            self.instance_this = Some(self.locals[0].clone());
        }
        if own_class.is_none()
            && let Some(receiver) = self.instance_this.clone()
        {
            body.extend(self.bind_own_class(signature.node, &receiver)?);
        }
        // An instance method reads its class's captures through `this`, a
        // static value through the class it was created for.
        let capture_receiver = if own_class.is_some() {
            self.locals.first().cloned()
        } else {
            self.instance_this.clone().filter(|local| {
                static_receiver || (method && matches!(local.r#type, Type::Object { .. }))
            })
        };
        if let Some(receiver) = capture_receiver
            && let Some((owner_class, captures)) =
                self.classes.lexical_method_captures(signature.node)
        {
            for (index, (symbol, _, ty)) in captures.into_iter().enumerate() {
                let local = self.construction_local(ty.clone(), self.reassignable_binding(symbol));
                self.bindings.insert(symbol, local.clone());
                self.note_member_capture(symbol, &receiver, index, &owner_class, &ty);
                body.push(Stmt::VarDecl {
                    local_id: local.id.clone(),
                    init: Expr::LibCall {
                        r#fn: "class.capture".into(),
                        args: vec![
                            Expr::VarRef {
                                local_id: receiver.id.clone(),
                                r#type: receiver.r#type.clone(),
                                loc: self.loc(signature.node),
                            },
                            Expr::NumLit {
                                value: index as f64,
                                spelling: None,
                                r#type: Type::F64,
                                loc: self.loc(signature.node),
                            },
                            Expr::StrLit {
                                value: owner_class.clone(),
                                r#type: Type::String,
                                loc: self.loc(signature.node),
                            },
                        ],
                        r#type: ty,
                        loc: self.loc(signature.node),
                    },
                    loc: self.loc(signature.node),
                });
            }
        }
        if !method && !static_receiver {
            body.extend(self.initialize_receiver(signature.node)?);
        }
        let source_parameters = receivers::parameters(signature.node);
        let parameter_offset = usize::from(method || static_receiver);
        let abi_parameters = &signature.params[parameter_offset..];
        let unpack_rest = signature.rest
            && abi_parameters.len() == 1
            && matches!(&abi_parameters[0].r#type, Type::Array { elem } if **elem == Type::Dyn)
            && (parameter_abi::is_javascript(signature.node)
                || parameters::arguments_reference(signature.node).is_some())
            && (source_parameters.len() > 1
                || source_parameters
                    .last()
                    .is_none_or(|param| param.dot_dot_dot_token().is_nil()));
        if unpack_rest {
            body.extend(self.bind_parameter(None, &abi_parameters[0])?);
            if let Some(arguments) = parameters::arguments_reference(signature.node) {
                let symbol = self.symbol(arguments);
                if symbol != 0 {
                    let local = self
                        .locals
                        .last()
                        .expect("arguments transport local")
                        .clone();
                    self.bindings.insert(symbol, local);
                }
            }
            body.extend(self.bind_erased_rest_formals(&source_parameters, &abi_parameters[0])?);
        }
        let source_parameter_count = source_parameters.len();
        for (node, param) in source_parameters
            .into_iter()
            .zip(abi_parameters)
            .filter(|_| !unpack_rest)
        {
            body.extend(self.bind_parameter(Some(node), param)?);
        }
        if !unpack_rest {
            for param in abi_parameters.iter().skip(source_parameter_count) {
                body.extend(self.bind_parameter(None, param)?);
            }
        }
        body.extend(self.hoist_local_vars(signature.node.body())?);
        body.extend(self.hoist_forward_closures(signature.node.body())?);
        body.extend(self.statements(signature.node.body().statements())?);
        self.complete_function_body(
            &mut body,
            &body_return,
            signature.node,
            "non-void function fallthrough is not ported",
        )?;
        self.share_member_captures(
            &mut body,
            signature.is_async || signature.generator.is_some(),
            signature.node,
        );
        if signature.generator.is_some() {
            // Generator continuations outlive the native stack segment. Keep
            // every binding in an owning traced cell so loop helpers and
            // resumed closures share exactly one mutable JavaScript binding.
            for local in &mut self.locals {
                local.boxed = true;
            }
        }
        self.instance_this = None;
        self.is_async_function = false;
        self.generator = None;
        Ok(Function {
            is_async: signature.is_async,
            generator: signature.generator,
            rest: signature.rest,
            adopts: None,
            name: signature.name,
            params: signature.params,
            captures: own_class.map(|class| vec![class]),
            return_type: body_return,
            locals: std::mem::take(&mut self.locals),
            body,
            loc: self.loc(signature.node),
        })
    }

    fn loc(&self, node: Node) -> Loc {
        // Helpers created while lowering declaration projections can carry a
        // synthetic/absent AST node.  A location is diagnostic metadata only;
        // asking the goported AST for `pos`/`end` on that sentinel panics
        // before the native subset can report or continue lowering it.
        if node.is_nil() {
            return Loc {
                file: self.file.clone(),
                start: 0,
                end: 0,
            };
        }
        Loc {
            file: self.file.clone(),
            start: node.pos().max(0),
            end: node.end(),
        }
    }
    fn refuse(&self, node: Node, detail: &str) -> String {
        refusal(&self.file, node, detail)
    }
    fn binding(&mut self, node: Node) -> Result<Local, String> {
        if let Some(binding) = self.commonjs_binding(node) {
            return Ok(binding);
        }
        let symbol = self.symbol(node);
        self.resolve_binding(symbol, node)
    }

    fn unbound_require_error(&self, node: Node) -> Expr {
        let loc = self.loc(node);
        Expr::Intrinsic {
            name: "global.unbound".into(),
            args: vec![Expr::StrLit {
                value: "require".into(),
                r#type: Type::String,
                loc: loc.clone(),
            }],
            r#type: Type::Dyn,
            loc,
        }
    }

    fn statements(
        &mut self,
        nodes: source_frontend::prelude::NodeSlice,
    ) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        for node in nodes {
            // Resolving the callee throws before evaluating arguments or
            // initializing this binding. Keep the throw in this exact block,
            // including try/catch, and avoid demanding unreachable exports.
            if node.kind() == SyntaxKind::VariableStatement
                && let list = node.declaration_list()
                && list.flags().intersects(NodeFlags::CONST | NodeFlags::LET)
                && let Some(declaration) = list.declarations().nodes().into_iter().next()
                && declaration.name().kind() == SyntaxKind::Identifier
                && !declaration.initializer().is_nil()
                && let call = receivers::reference_node(declaration.initializer())
                && commonjs::unbound_esm_require(self.checker, call)
            {
                out.push(Stmt::Throw {
                    value: self.unbound_require_error(call),
                    loc: self.loc(call),
                });
                break;
            }
            out.extend(self.statement(node)?);
        }
        Ok(out)
    }
    fn statement(&mut self, node: Node) -> Result<Vec<Stmt>, String> {
        if self.diagnostic_errors.is_none() {
            return self.statement_inner(node);
        }
        let restore = self.diagnostic_checkpoint();
        match self.statement_inner(node) {
            Ok(statements) => Ok(statements),
            Err(error) => {
                restore(self);
                self.diagnostic_errors.as_mut().unwrap().push(error);
                Ok(Vec::new())
            }
        }
    }

    fn statement_inner(&mut self, node: Node) -> Result<Vec<Stmt>, String> {
        if node.is_nil() {
            return Err("JSRN9001: frontend received an absent statement node".into());
        }
        if std::env::var("JS_RUST_TRACE_STATEMENTS")
            .is_ok_and(|filter| filter == "1" || self.file.replace('\\', "/").contains(&filter))
        {
            eprintln!(
                "js-rust: lowering statement {:?} at {}:{}..{} (+{} ms)",
                node.kind(),
                self.file,
                node.pos(),
                node.end(),
                crate::trace_elapsed_ms()
            );
        }
        if let Some(body) = self.enum_statement(node)? {
            return Ok(body);
        }
        let loc = self.loc(node);
        let stmt = match node.kind() {
            SyntaxKind::ExportAssignment
                if self
                    .default_exports
                    .contains_key(&declarations::Key::of(node)) =>
            {
                let binding = self.default_exports[&declarations::Key::of(node)].clone();
                let value = self.expected_expression(node.expression(), binding.r#type)?;
                Stmt::Assign {
                    local_id: binding.id,
                    value,
                    initializes_global: true,
                    loc,
                }
            }
            SyntaxKind::ExportAssignment
                if self
                    .unobserved_default_exports
                    .contains(&declarations::Key::of(node)) =>
            {
                let value = self.expression(node.expression())?;
                let value = if matches!(value.ty(), Type::Null | Type::Undefined) {
                    self.coerce(value, Type::Dyn, node)?
                } else {
                    value
                };
                Stmt::Expression { expr: value, loc }
            }
            SyntaxKind::ClassDeclaration => return self.class_declaration(node),
            SyntaxKind::FunctionDeclaration
                if self.return_type.is_none() && node.parent().kind() == SyntaxKind::SourceFile =>
            {
                return Ok(vec![]);
            }
            SyntaxKind::FunctionDeclaration
                if self.return_type.is_some() || node.parent().kind() == SyntaxKind::Block =>
            {
                // Strict-mode block functions (for example in an `if` at
                // module scope) are block-scoped local bindings.
                return self.local_function_declaration(node);
            }
            SyntaxKind::ImportDeclaration | SyntaxKind::ExportDeclaration => return Ok(vec![]),
            SyntaxKind::TryStatement => return self.try_statement(node),
            SyntaxKind::WhileStatement => return self.while_statement(node),
            SyntaxKind::DoStatement => return self.do_statement(node),
            SyntaxKind::ForStatement => return self.for_statement(node),
            SyntaxKind::ForOfStatement => return self.for_of_statement(node),
            SyntaxKind::ForInStatement => return self.for_in_statement(node),
            SyntaxKind::LabeledStatement if self.labeled_block_target(node) => {
                return self.labeled_block_statement(node);
            }
            SyntaxKind::LabeledStatement => return self.statement(node.statement()),
            SyntaxKind::SwitchStatement => return self.switch_statement(node),
            SyntaxKind::BreakStatement | SyntaxKind::ContinueStatement => self.loop_jump(node)?,
            SyntaxKind::ThrowStatement => {
                let value = self.expression(node.expression())?;
                let value = if matches!(value.ty(), Type::Null | Type::Undefined) {
                    self.coerce(value, Type::Dyn, node)?
                } else {
                    value
                };
                if value.ty() == Type::Void {
                    return Err(self.refuse(node, "void throw payload is not ported"));
                }
                Stmt::Throw { value, loc }
            }
            SyntaxKind::ReturnStatement => {
                let ret = self
                    .return_type
                    .clone()
                    .ok_or_else(|| self.refuse(node, "return outside a function"))?;
                if !node.expression().is_nil()
                    && let Some(body) = self.nested_await_return(node, &ret)?
                {
                    return Ok(body);
                }
                if !node.expression().is_nil()
                    && let Some(body) = self.nested_await_call_return(node, &ret)?
                {
                    return Ok(body);
                }
                if !node.expression().is_nil()
                    && let Some(body) = self.nested_await_string_method_return(node, &ret)?
                {
                    return Ok(body);
                }
                let value = if node.expression().is_nil() {
                    if ret == Type::Void {
                        None
                    } else {
                        Some(
                            self.undefined_return(ret.clone(), node)
                                .map_err(|_| self.refuse(node, "return coercion is not ported"))?,
                        )
                    }
                } else if self.is_async_function
                    && matches!(self.ty(node.expression()), Ok(Type::Promise { .. }))
                {
                    // `return promise` in an async function assimilates the
                    // promise exactly like a terminal await before settling
                    // the outer async result. Contextualize an erased
                    // JavaScript Promise payload from the represented async
                    // result; the resumed value is still checked before the
                    // outer promise is fulfilled.
                    let promise = self.expected_expression(
                        node.expression(),
                        Type::Promise {
                            inner: Box::new(ret.clone()),
                        },
                    )?;
                    Some(self.returned_promise(promise, &ret, node.expression()))
                } else if self.is_async_function
                    && let Some(value) = self.async_union_return(node.expression(), &ret)?
                {
                    Some(value)
                } else if self.is_async_function
                    && !matches!(ret, Type::Promise { .. })
                    && primitives::primitive_source(node.expression()).kind()
                        == SyntaxKind::CallExpression
                    && matches!(self.ty(node.expression()), Ok(Type::Dyn))
                {
                    // An erased JavaScript receiver (`this` in a class with a
                    // dynamic base) can still resolve to a native async
                    // method. When the lowered call produces a represented
                    // Promise, `return call()` assimilates it like a terminal
                    // await; any other result keeps the ordinary boundary.
                    let value = self.expression(node.expression())?;
                    if matches!(value.ty(), Type::Promise { .. }) {
                        let promise = self.coerce(
                            value,
                            Type::Promise {
                                inner: Box::new(ret.clone()),
                            },
                            node.expression(),
                        )?;
                        Some(self.returned_promise(promise, &ret, node.expression()))
                    } else if value.ty() == Type::Dyn
                        && ret != Type::Dyn
                        && self.generator.is_none()
                    {
                        Some(self.returned_promise(value, &ret, node.expression()))
                    } else if value.ty() == Type::Dyn && !matches!(ret, Type::Dyn | Type::Void) {
                        // `return client.connect()` on an erased receiver may
                        // produce a promise at runtime; the async result adopts
                        // it (PromiseResolve) before the declared view check.
                        let promise = Expr::Intrinsic {
                            name: "promise.resolve".into(),
                            args: vec![value],
                            r#type: Type::Promise {
                                inner: Box::new(Type::Dyn),
                            },
                            loc: self.loc(node.expression()),
                        };
                        let awaited = Expr::Await {
                            value: Box::new(promise),
                            r#type: Type::Dyn,
                            loc: self.loc(node.expression()),
                        };
                        Some(self.coerce(awaited, ret.clone(), node.expression())?)
                    } else {
                        Some(self.coerce(value, ret.clone(), node.expression())?)
                    }
                } else if node.expression().kind() == SyntaxKind::AwaitExpression {
                    let await_node = node.expression();
                    // Preserve every async `return await` in the IR.  Whether
                    // its surrounding control flow has a native continuation
                    // is an emitter concern: deciding that here used only the
                    // immediate syntax parent, so valid branches and
                    // try/finally regions were rejected before the whole
                    // function could be planned.
                    Some(self.terminal_await(await_node, &ret)?)
                } else {
                    Some(self.expected_expression(node.expression(), ret.clone())?)
                };
                let value = match value {
                    Some(value)
                        if value.ty() != ret
                            && matches!(value.ty(), Type::Record { .. })
                            && matches!(ret, Type::Record { .. }) =>
                    {
                        // A JavaScript literal may retain the owning layout
                        // of a nested mutable record. At a declared function
                        // boundary, project the existing shared store rather
                        // than returning a different ABI or copying fields.
                        Some(self.coerce(value, ret.clone(), node.expression())?)
                    }
                    // A generator expression retains its yield and completion
                    // types while lowering its body. Adapt the returned
                    // function to the declared result slot without invoking it.
                    Some(value)
                        if matches!(
                            (value.ty(), &ret),
                            (
                                Type::Func { params, rest, ret: result },
                                Type::Func { params: expected, rest: expected_rest, ret: slot },
                            ) if params == *expected && rest == *expected_rest
                                && matches!(*result, Type::Generator { .. })
                                && **slot == Type::Dyn
                        ) =>
                    {
                        Some(self.coerce(value, ret.clone(), node.expression())?)
                    }
                    value => value,
                };
                let value = match value {
                    Some(value)
                        if self.is_async_function
                            && self.generator.is_some()
                            && !node.expression().is_nil() =>
                    {
                        Some(Self::async_generator_result(
                            value,
                            node.expression(),
                            loc.clone(),
                        ))
                    }
                    value => value,
                };
                let actual = value.as_ref().map_or(Type::Void, Expr::ty);
                if actual != ret {
                    return Err(self.refuse(
                        node,
                        &format!(
                            "return coercion is not ported: lowered {actual:?}, expected {ret:?}"
                        ),
                    ));
                }
                Stmt::Return { value, loc }
            }
            // A native program has no debugger to stop in.
            SyntaxKind::DebuggerStatement
            | SyntaxKind::EmptyStatement
            | SyntaxKind::InterfaceDeclaration
            | SyntaxKind::JsTypeAliasDeclaration
            | SyntaxKind::TypeAliasDeclaration => return Ok(vec![]),
            SyntaxKind::ModuleDeclaration
                if node.modifier_flags().intersects(ModifierFlags::AMBIENT) =>
            {
                return Ok(vec![]);
            }
            // JavaScript has no namespace syntax: a module declaration in a JS
            // file is a reparsed dotted JSDoc `@typedef rpc.Name` (protobufjs),
            // which declares only a type.
            SyntaxKind::ModuleDeclaration if parameter_abi::is_javascript(node) => {
                return Ok(vec![]);
            }
            SyntaxKind::Block => {
                let mut body = self.hoist_forward_closures(node)?;
                body.extend(self.statements(node.statements())?);
                Stmt::Block { body, loc }
            }
            SyntaxKind::VariableStatement | SyntaxKind::VariableDeclarationList => {
                let list = if node.kind() == SyntaxKind::VariableDeclarationList {
                    node
                } else {
                    node.declaration_list()
                };
                let flags = list.flags();
                if !flags.intersects(NodeFlags::LET | NodeFlags::CONST) {
                    return self.var_statement(node);
                }
                if node.modifier_flags().intersects(ModifierFlags::AMBIENT) {
                    // An ambient mutable binding has no initializer or
                    // runtime storage. Treating it as an undefined constant
                    // would turn an unbound read into a successful read.
                    if flags.intersects(NodeFlags::LET) {
                        return Err(self
                            .refuse(node, "ambient lexical declarations have no native storage"));
                    }
                    // Bundlers commonly inject declared build constants. In a
                    // standalone native binary no host binding exists, so the
                    // JavaScript-observable value is absent: `typeof NAME`
                    // must be "undefined" and guarded fallback branches must
                    // remain usable. Materialize one undefined module cell;
                    // builds may later override it through an explicit define
                    // surface without changing the IR binding identity.
                    let mut out = Vec::new();
                    for declaration in list.declarations().nodes() {
                        let name = declaration.name();
                        if name.kind() != SyntaxKind::Identifier {
                            return Err(self.refuse(
                                declaration,
                                "ambient destructuring declarations are not ported",
                            ));
                        }
                        let symbol = self.symbol(name);
                        let local = if let Some(local) = self.module_bindings.get(&symbol) {
                            local.clone()
                        } else {
                            let value_type = self.storage_type(name)?;
                            let storage =
                                self.undefined_storage_type(value_type.clone(), declaration)?;
                            self.module_vars.insert(symbol, value_type.clone());
                            self.var_types.insert(symbol, value_type);
                            self.module_binding(name, storage, false)
                        };
                        out.push(Stmt::Assign {
                            local_id: local.id,
                            initializes_global: true,
                            value: self.var_undefined(local.r#type, declaration)?,
                            loc: self.loc(declaration),
                        });
                    }
                    return Ok(out);
                }
                let mut out = Vec::new();
                for declaration in list.declarations().nodes() {
                    let name = declaration.name();
                    // `const X = require('stream').Readable` keeps its value
                    // too: direct calls lower to the native member binding,
                    // while value uses (`X.call(this, o)`) read the variable.
                    if name.kind() != SyntaxKind::Identifier
                        && self
                            .commonjs
                            .native_declarations
                            .contains(&declarations::Key::of(declaration))
                    {
                        if name.kind() == SyntaxKind::ObjectBindingPattern {
                            let mut require_call = declaration.initializer();
                            while require_call.kind() == SyntaxKind::ParenthesizedExpression {
                                require_call = require_call.expression();
                            }
                            let module = self
                                .native_require_calls
                                .get(&declarations::Key::of(require_call))
                                .copied();
                            if module == Some("buffer") {
                                // `const { kMaxLength, Buffer } = require('buffer')`:
                                // destructure the runtime module object itself.
                                let init = Expr::Intrinsic {
                                    name: "global.bufferModule".into(),
                                    args: vec![],
                                    r#type: Type::Dyn,
                                    loc: self.loc(declaration.initializer()),
                                };
                                out.extend(self.object_binding_value(
                                    name,
                                    init,
                                    !flags.intersects(NodeFlags::CONST),
                                    node.parent().kind() == SyntaxKind::SourceFile,
                                    declaration,
                                )?);
                                continue;
                            }
                            let mut fields = Vec::new();
                            for element in name.elements() {
                                if element.kind() != SyntaxKind::BindingElement
                                    || !element.dot_dot_dot_token().is_nil()
                                    || !matches!(
                                        element.name().kind(),
                                        SyntaxKind::Identifier | SyntaxKind::ObjectBindingPattern
                                    )
                                {
                                    return Err(self.refuse(
                                        element,
                                        "native require bindings need named non-rest object members",
                                    ));
                                }
                                let key = element.property_name_or_name().text().to_owned();
                                let member_object = (element.name().kind()
                                    == SyntaxKind::ObjectBindingPattern)
                                    .then(|| {
                                        module.filter(|module| {
                                            Self::native_member_namespace(module, &key).is_none()
                                        })
                                    })
                                    .flatten();
                                let value = if let Some(module) = member_object {
                                    // A nested pattern over a plain object member
                                    // (`constants: { DEFLATE }` of zlib).
                                    if !builtins::node_constant(module, &key) {
                                        return Err(self.refuse(
                                            element,
                                            &format!("native module member object '{module}.{key}' is not ported"),
                                        ));
                                    }
                                    self.node_module_constant(element, module, &key)
                                } else {
                                    self.native_require_pattern_value(element.name())?
                                };
                                fields.push(ir::DynamicField {
                                    key: Expr::StrLit {
                                        value: key,
                                        r#type: Type::String,
                                        loc: self.loc(element),
                                    },
                                    value,
                                });
                            }
                            let init = Expr::DynObjLit {
                                fields,
                                r#type: Type::Dyn,
                                loc: self.loc(declaration.initializer()),
                            };
                            out.extend(self.object_binding_value(
                                name,
                                init,
                                !flags.intersects(NodeFlags::CONST),
                                node.parent().kind() == SyntaxKind::SourceFile,
                                declaration,
                            )?);
                        }
                        continue;
                    }
                    let symbol = self.symbol(name);
                    if self.native_namespaces.contains_key(&symbol) {
                        continue;
                    }
                    if name.kind() == SyntaxKind::ArrayBindingPattern {
                        out.extend(self.array_binding_declaration(
                            declaration,
                            !flags.intersects(NodeFlags::CONST),
                            node.parent().kind() == SyntaxKind::SourceFile,
                        )?);
                        continue;
                    }
                    if name.kind() == SyntaxKind::ObjectBindingPattern {
                        out.extend(self.object_binding_declaration(
                            declaration,
                            !flags.intersects(NodeFlags::CONST),
                            node.parent().kind() == SyntaxKind::SourceFile,
                        )?);
                        continue;
                    }
                    if name.kind() != SyntaxKind::Identifier {
                        return Err(self
                            .refuse(declaration, "identifier lexical declarations are required"));
                    }
                    if let Some(forward) = self.initialize_forward_closure(declaration, flags)? {
                        out.extend(forward);
                        continue;
                    }
                    if let Some(recursive) = self.recursive_const_closure(
                        declaration,
                        flags,
                        node.parent().kind() == SyntaxKind::SourceFile,
                    )? {
                        out.extend(recursive);
                        continue;
                    }
                    // Split a direct awaited string-method initializer into a
                    // suspension and a post-resume lexical initialization.
                    if !declaration.initializer().is_nil() {
                        let initializer = primitives::primitive_source(declaration.initializer());
                        if initializer.kind() == SyntaxKind::CallExpression
                            && initializer.arguments().is_empty()
                        {
                            let member = primitives::primitive_source(initializer.expression());
                            if member.kind() == SyntaxKind::PropertyAccessExpression
                                && member.question_dot_token().is_nil()
                            {
                                let awaited_node =
                                    primitives::primitive_source(member.expression());
                                let method = member.name().text();
                                let method_symbol = self.symbol(member.name());
                                if awaited_node.kind() == SyntaxKind::AwaitExpression
                                    && matches!(
                                        method,
                                        "trim"
                                            | "trimStart"
                                            | "trimEnd"
                                            | "toLowerCase"
                                            | "toUpperCase"
                                    )
                                    && (self.primitive_symbol(
                                        method_symbol,
                                        method,
                                        Some("String"),
                                    ) || method_symbol == 0)
                                    && self.simple_await_declaration(declaration)
                                    && self.storage_type(name)? == Type::String
                                {
                                    let awaited =
                                        self.terminal_await(awaited_node, &Type::String)?;
                                    let resumed = self.construction_local(Type::String, false);
                                    let local = Local {
                                        id: format!("v{}", self.locals.len()),
                                        name: name.text().into(),
                                        r#type: Type::String,
                                        mutable: !flags.intersects(NodeFlags::CONST),
                                        boxed: false,
                                    };
                                    self.bindings.insert(symbol, local.clone());
                                    self.locals.push(local.clone());
                                    out.push(Stmt::VarDecl {
                                        local_id: resumed.id.clone(),
                                        init: awaited,
                                        loc: self.loc(awaited_node),
                                    });
                                    out.push(Stmt::VarDecl {
                                        local_id: local.id,
                                        init: Expr::StringIntrinsic {
                                            method: method.into(),
                                            receiver: Box::new(
                                                self.construction_read(&resumed, awaited_node),
                                            ),
                                            args: vec![],
                                            r#type: Type::String,
                                            loc: self.loc(initializer),
                                        },
                                        loc: self.loc(declaration),
                                    });
                                    continue;
                                }
                            }
                        }
                    }
                    let initializer = declaration.initializer();
                    let dynamic_native_namespace = if !initializer.is_nil()
                        && initializer.kind() == SyntaxKind::AwaitExpression
                    {
                        let call = initializer.expression();
                        if call.kind() == SyntaxKind::CallExpression
                            && call.expression().kind() == SyntaxKind::ImportKeyword
                            && call.arguments().len() == 1
                        {
                            let specifier = call.arguments().get(0);
                            let module = self
                                .static_builtin_import_specifier(specifier)
                                .and_then(|literal| builtins::module(literal.text()));
                            if let Some(module) = module
                                && specifier.kind() == SyntaxKind::Identifier
                            {
                                self.validate_constant_builtin_namespace(
                                    declaration,
                                    name,
                                    module,
                                )?;
                            }
                            module
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(module) = dynamic_native_namespace {
                        self.bind_native_namespace(name, module);
                    }
                    let tls_peer_value =
                        !initializer.is_nil() && self.tls_peer_certificate_call(initializer);
                    let json_owned_result =
                        !initializer.is_nil() && self.json_stringify_result(initializer);
                    let owning_function_result =
                        !initializer.is_nil() && self.owning_function_result_call(initializer);
                    let descriptor_owned_result =
                        !initializer.is_nil() && self.object_descriptor_result(initializer);
                    let nonnull_array_element = self.inferred_nonnull_array_element(declaration);
                    let nonnull_array_removal = self.inferred_nonnull_array_removal(declaration);
                    let storage = if nonnull_array_element
                        || nonnull_array_removal
                        || tls_peer_value
                        || dynamic_native_namespace.is_some()
                        || json_owned_result
                        || owning_function_result
                        || (!initializer.is_nil()
                            && (self.native_dynamic_result_call(initializer)
                                || self.native_computed_symbol_result_call(initializer)
                                || self.erased_regex_exec(initializer)
                                || self.timer_optional_method_value(initializer)))
                    {
                        Ok(Type::Dyn)
                    } else {
                        self.storage_type(name)
                    };
                    let storage = if self.contextual_empty_object_is_open(declaration, &storage) {
                        Ok(Type::Dyn)
                    } else {
                        storage
                    };
                    // The checker's view of `stack.slice(2)` on `string & any[]`
                    // is not the live value; reads keep the owning value.
                    if !initializer.is_nil() && self.intersection_receiver_call(initializer) {
                        self.native_dynamic_values.insert(symbol);
                    }
                    if !initializer.is_nil() && self.rebound_collection_result_call(initializer) {
                        self.native_dynamic_values.insert(symbol);
                        self.rebound_collections.insert(symbol);
                    }
                    // Type assertions and non-null assertions disappear at
                    // runtime. Inspect the underlying indexed source so an
                    // inferred local retains an actual undefined result.
                    let source_initializer = if declaration.initializer().is_nil() {
                        declaration.initializer()
                    } else {
                        primitives::primitive_source(declaration.initializer())
                    };
                    if std::env::var_os("JS_RUST_TRACE_RECORD_VIEWS").is_some()
                        && !source_initializer.is_nil()
                        && source_initializer.kind() == SyntaxKind::CallExpression
                    {
                        eprintln!(
                            "js-rust: local-record-view name={} js={} flags={:?} source={:?} storage={:?} declared={:?} annotationNil={}",
                            name.text(),
                            parameter_abi::is_javascript(declaration),
                            flags,
                            source_initializer.kind(),
                            storage.as_ref().ok(),
                            self.declared(declaration),
                            declaration.type_().is_nil(),
                        );
                    }
                    let assertion_source = if !initializer.is_nil() {
                        let file = get_source_file_of_node(declaration);
                        let text = source_file_text(file);
                        let start = get_token_pos_of_node(declaration, file, false).max(0) as usize;
                        let end = declaration.end().max(0) as usize;
                        text.get(start..end).map(str::to_owned)
                    } else {
                        None
                    };
                    let open_record_assertion = assertion_source.as_deref().is_some_and(|source| {
                        source.contains(" as Record<") || source.contains("<Record<")
                    });
                    let namespace_index_snapshot =
                        if open_record_assertion && !source_initializer.is_nil() {
                            self.namespace_index_snapshot(source_initializer)?
                        } else {
                            None
                        };
                    let (ty, init) = if declaration.initializer().is_nil() {
                        let value_type = storage?;
                        let ty = self.undefined_storage_type(value_type.clone(), declaration)?;
                        self.var_types.insert(symbol, value_type);
                        self.var_defined.remove(&symbol);
                        let init = self.coerce(
                            Expr::UnitLit {
                                unit: "undefined",
                                r#type: Type::Undefined,
                                loc: self.loc(declaration),
                            },
                            ty.clone(),
                            declaration,
                        )?;
                        (ty, init)
                    } else if parameter_abi::is_javascript(declaration)
                        && source_initializer.kind() == SyntaxKind::NullKeyword
                        && storage.as_ref().is_ok_and(|ty| {
                            matches!(
                                ty,
                                Type::Record { .. } | Type::Object { .. } | Type::Func { .. }
                            )
                        })
                    {
                        // `/** @type {ClientHttp2Stream} */ let stream = null`
                        // (undici): JSDoc describes the later value; the slot
                        // also holds its initial null.
                        let declared = storage?;
                        let ty = self
                            .intern_union(vec![declared.clone(), Type::Null])
                            .unwrap_or(Type::Dyn);
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, ty.clone(), declaration)?;
                        (ty, init)
                    } else if self
                        .symbol_initializer_storage(source_initializer)
                        .is_some()
                    {
                        let init = self.expression(source_initializer)?;
                        (Type::Symbol, init)
                    } else if dynamic_native_namespace.is_some() {
                        let init = self.expected_expression(initializer, Type::Dyn)?;
                        (Type::Dyn, init)
                    } else if self.error_prototype_owner(source_initializer).is_some() {
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if self.native_weak_reference_constructor(source_initializer) {
                        // Weak references are represented by opaque NativeValue
                        // owners. The checker exposes structural WeakRef and
                        // FinalizationRegistry interfaces that must not be
                        // projected into closed record layouts.
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if nonnull_array_removal {
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if nonnull_array_element {
                        let init = self.expression(source_initializer)?;
                        let init = match init {
                            Expr::DynCheck { value, .. }
                                if matches!(value.as_ref(), Expr::DynKeyGet { .. }) =>
                            {
                                *value
                            }
                            value @ Expr::DynKeyGet { .. } => value,
                            init => self
                                .raw_array_element(&init, source_initializer)
                                .ok_or_else(|| {
                                    self.refuse(
                                        source_initializer,
                                        "asserted array element requires an owning dynamic value",
                                    )
                                })?,
                        };
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if descriptor_owned_result {
                        let init = self.expression(source_initializer)?;
                        let init = match init {
                            Expr::DynCheck { value, .. } if matches!(value.as_ref(), Expr::LibCall { r#fn, .. } if r#fn == "dyn.getOwnPropertyDescriptor") => {
                                *value
                            }
                            init => init,
                        };
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if parameter_abi::is_javascript(declaration)
                        && declaration.type_().is_nil()
                        && !source_initializer.is_nil()
                        && source_initializer.kind() == SyntaxKind::PropertyAccessExpression
                        && source_initializer.expression().kind() == SyntaxKind::ThisKeyword
                        && matches!(&storage, Ok(Type::Dyn | Type::Object { .. }))
                        && matches!(self.ty(source_initializer), Ok(Type::Object { .. }))
                    {
                        // An erased method can run with a different receiver.
                        // Read its live property before checking an inferred
                        // class, including when a getter returns a sibling.
                        let value = self.condition_value(source_initializer)?;
                        let ty = if value.ty() == Type::Dyn {
                            Type::Dyn
                        } else {
                            storage?
                        };
                        let init = self.coerce(value, ty.clone(), source_initializer)?;
                        if ty == Type::Dyn {
                            self.var_types.insert(symbol, Type::Dyn);
                            self.var_defined.remove(&symbol);
                            self.native_dynamic_values.insert(symbol);
                        }
                        (ty, init)
                    } else if tls_peer_value {
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if json_owned_result || owning_function_result {
                        // The function can return an owning value even when
                        // its declaration projects away undefined. Retain
                        // that value until the consumer observes it.
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if self.native_computed_symbol_result_call(source_initializer)
                        || self.erased_regex_exec(source_initializer)
                        || self.timer_optional_method_value(source_initializer)
                    {
                        // A computed protocol call returns a NativeValue owner.
                        // Checker declarations may describe it as Generator,
                        // but projecting that erased iterator into a compiled
                        // generator handle would lose its runtime identity.
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if parameter_abi::is_javascript(declaration)
                        && declaration.type_().is_nil()
                        && source_initializer.kind() == SyntaxKind::CallExpression
                        && source_initializer.expression().kind()
                            == SyntaxKind::PropertyAccessExpression
                        && source_initializer.expression().name().text() == "assign"
                        && self.standard_object(source_initializer.expression().expression())
                        && let Some(target) = source_initializer.arguments().into_iter().next()
                        && target.kind() == SyntaxKind::Identifier
                        && self
                            .binding(target)
                            .is_ok_and(|binding| binding.r#type == Type::Caught)
                    {
                        // The checker only sees the source fields here. Keep the
                        // identity and brand of the actual thrown assignment target.
                        let init = self
                            .callable_assign_expected(source_initializer, Some(Type::Dyn))?
                            .ok_or_else(|| {
                                self.refuse(source_initializer, "unrepresented catch assignment")
                            })?;
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, self.coerce(init, Type::Dyn, source_initializer)?)
                    } else if self.byte_subclass_species_call(source_initializer) {
                        self.byte_species_bindings.insert(symbol);
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if self.native_dynamic_result_call(source_initializer) {
                        // The manifest owns this erased result contract. Keep
                        // the runtime NativeValue instead of projecting it into
                        // a declaration-only callable record (for example
                        // util.debuglog's callable plus `.enabled` surface).
                        let (module, member) = self
                            .native_dynamic_result_binding(source_initializer)
                            .expect("checked native dynamic binding");
                        let init = self.native_call(source_initializer, module, &member)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.native_dynamic_values.insert(symbol);
                        (Type::Dyn, init)
                    } else if let Some(init) =
                        self.stored_map_keys_initializer(source_initializer)?
                    {
                        // Newer lib.d.ts revisions expose MapIterator as a
                        // large structural helper interface. The native owner
                        // is deliberately the compact stateful key snapshot,
                        // not a copied record projection of that interface.
                        self.var_types.insert(symbol, init.ty());
                        self.var_defined.remove(&symbol);
                        (init.ty(), init)
                    } else if self.is_proxy_new(source_initializer) {
                        let init = self.expression(source_initializer)?;
                        (Type::Dyn, init)
                    } else if let Some(init) = namespace_index_snapshot {
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        (Type::Dyn, init)
                    } else if declaration.type_().is_nil()
                        && matches!(
                            source_initializer.kind(),
                            SyntaxKind::NewExpression | SyntaxKind::Identifier
                        )
                        && storage
                            .as_ref()
                            .is_ok_and(|ty| matches!(ty, Type::Record { .. }))
                    {
                        // A declaration-backed class factory can make the
                        // checker expose `new Constructor()` as a structural
                        // interface even though lowering has recovered the
                        // concrete native class. An unannotated local owns that
                        // instance; aliases must keep the same owner rather
                        // than copying it into the public record projection.
                        let projected = storage?;
                        let init = self.expression(source_initializer)?;
                        if matches!(init.ty(), Type::Object { .. }) {
                            (init.ty(), init)
                        } else {
                            let init = self.coerce(init, projected.clone(), source_initializer)?;
                            (projected, init)
                        }
                    } else if flags.intersects(NodeFlags::CONST)
                        && node.parent().kind() != SyntaxKind::SourceFile
                        && declaration.type_().is_nil()
                        && self.child_projected_type(source_initializer) == Some(Type::Child)
                    {
                        let init = self.expression(declaration.initializer())?;
                        (Type::Child, init)
                    } else if open_record_assertion
                        && self.declared(declaration).is_none()
                        && declaration.type_().is_nil()
                    {
                        let init = self.expression(source_initializer)?;
                        let init = self.coerce(init, Type::Dyn, source_initializer)?;
                        self.var_types.insert(symbol, Type::Dyn);
                        self.var_defined.remove(&symbol);
                        (Type::Dyn, init)
                    } else if storage.is_err()
                        && ((declaration.type_().is_nil() && self.declared(declaration).is_none())
                            || (flags.intersects(NodeFlags::CONST)
                                && parameter_abi::is_javascript(declaration)
                                && matches!(
                                    source_initializer.kind(),
                                    SyntaxKind::ObjectLiteralExpression
                                        | SyntaxKind::ArrayLiteralExpression
                                )))
                    {
                        let init = self.expression(declaration.initializer())?;
                        // An inferred const can own the boxed undefined value.
                        // The common declaration path below performs the boxing.
                        if matches!(init.ty(), Type::Void | Type::Null)
                            || (init.ty() == Type::Undefined && !flags.intersects(NodeFlags::CONST))
                        {
                            return Err(
                                self.refuse(declaration, "initializer has no native storage type")
                            );
                        }
                        (init.ty(), init)
                    } else if flags.intersects(NodeFlags::CONST)
                        && parameter_abi::is_javascript(declaration)
                        && declaration.type_().is_nil()
                        && source_initializer.kind() == SyntaxKind::ObjectLiteralExpression
                        && storage
                            .as_ref()
                            .is_ok_and(|ty| matches!(ty, Type::Record { .. }))
                    {
                        let inferred = storage?;
                        let init = self.expression(declaration.initializer())?;
                        if self.call_record_storage(&init.ty(), &inferred) {
                            (init.ty(), init)
                        } else {
                            let init =
                                self.coerce(init, inferred.clone(), declaration.initializer())?;
                            (inferred, init)
                        }
                    } else if flags.intersects(NodeFlags::CONST)
                        && parameter_abi::is_javascript(declaration)
                        && declaration.type_().is_nil()
                        && matches!(
                            source_initializer.kind(),
                            SyntaxKind::CallExpression | SyntaxKind::PropertyAccessExpression
                        )
                        && storage.as_ref().is_ok_and(|ty| *ty == Type::Dyn)
                    {
                        let init = self.expression(declaration.initializer())?;
                        let checked_dynamic = self.ty(source_initializer).ok() == Some(Type::Dyn);
                        if !checked_dynamic
                            && init.ty() != Type::Dyn
                            && self.dynamic_erasure_reason(&init.ty()).is_none()
                        {
                            (init.ty(), init)
                        } else {
                            let init = self.coerce(init, Type::Dyn, declaration.initializer())?;
                            (Type::Dyn, init)
                        }
                    } else if flags.intersects(NodeFlags::CONST)
                        && parameter_abi::is_javascript(declaration)
                        && declaration.type_().is_nil()
                        && matches!(
                            source_initializer.kind(),
                            SyntaxKind::CallExpression | SyntaxKind::PropertyAccessExpression
                        )
                        && storage
                            .as_ref()
                            .is_ok_and(|ty| matches!(ty, Type::Union { .. }))
                    {
                        // A checked JavaScript facade can attach a structural
                        // union projection to an unannotated call/property
                        // local even though the producer publishes one concrete
                        // shared record ABI. Preserve that producer storage
                        // rather than manufacturing an ambiguous union tag.
                        let inferred = storage?;
                        let init = self.expression(declaration.initializer())?;
                        if self.call_record_storage(&init.ty(), &inferred) {
                            (init.ty(), init)
                        } else {
                            let init =
                                self.coerce(init, inferred.clone(), declaration.initializer())?;
                            (inferred, init)
                        }
                    } else if self.bun_ffi_dlopen_call(source_initializer) {
                        // The declaration-file return is an open Bun FFI
                        // object. This supported descriptor owns a compact
                        // native console token instead of a structural copy.
                        let init = self.expression(declaration.initializer())?;
                        (init.ty(), init)
                    } else if self.bun_ffi_kernel_call(source_initializer) {
                        // Pointer and result values from the translated facade
                        // retain the compact native representation selected by
                        // the call instead of declaration-file pointer records.
                        let init = self.expression(declaration.initializer())?;
                        (init.ty(), init)
                    } else if self.javascript_prototype_value_candidate(source_initializer) {
                        let init = self.expression(declaration.initializer())?;
                        if init.ty() == Type::Dyn {
                            self.var_types.insert(symbol, Type::Dyn);
                            self.var_defined.remove(&symbol);
                            (Type::Dyn, init)
                        } else {
                            let ty = storage?;
                            let init = self.coerce(init, ty.clone(), declaration.initializer())?;
                            (ty, init)
                        }
                    } else if self.dynamic_callable_initializer(source_initializer) {
                        let init = self.expression(declaration.initializer())?;
                        if init.ty() == Type::Dyn {
                            // Function.call/apply can return any JavaScript
                            // value despite a declaration-only result type.
                            // The binding owns that value until a real typed
                            // consumer requires a projection.
                            self.var_types.insert(symbol, Type::Dyn);
                            self.var_defined.remove(&symbol);
                            (Type::Dyn, init)
                        } else {
                            let ty = storage?;
                            let init = self.coerce(init, ty.clone(), declaration.initializer())?;
                            (ty, init)
                        }
                    } else if node.parent().kind() != SyntaxKind::SourceFile
                        && flags.intersects(NodeFlags::CONST)
                        && !parameter_abi::is_javascript(declaration)
                        && declaration.type_().is_nil()
                        && self.declared(declaration).is_none()
                        && declaration.initializer().kind() == SyntaxKind::CallExpression
                        && let Ok(Type::Record { shape_id: checked }) = &storage
                        && !self.records[*checked].fields.is_empty()
                        && self.records[*checked].fields.iter().all(|field| {
                            field.name != callables::CALL_FIELD
                                && matches!(&field.r#type, Type::Func { params, ret, .. }
                                    if matches!(ret.as_ref(), Type::Record { .. })
                                        || params.iter().any(|p| matches!(p, Type::Record { .. })))
                        })
                    {
                        // Like captured factory results, an inferred local
                        // owns the producer's methods. Apply a checked result
                        // view when the method is called, preserving identity.
                        let call = declaration.initializer();
                        let init = self.expression(call)?;
                        if let Type::Record { shape_id } = init.ty()
                            && self.same_factory_methods(shape_id, *checked)
                        {
                            self.var_types.insert(symbol, init.ty());
                            (init.ty(), init)
                        } else {
                            let ty = storage?;
                            let init = self.coerce(init, ty.clone(), call)?;
                            (ty, init)
                        }
                    } else if self.inferred_call_local(declaration, node, flags) {
                        let inferred = storage?;
                        let init = if self.planned_local_storage.get(&symbol) == Some(&inferred)
                            && declaration.initializer().kind() == SyntaxKind::CallExpression
                        {
                            // A later represented consumer (for example a
                            // class-field array push) can establish the owning
                            // ABI for an otherwise erased JavaScript call.
                            // Feed that context into the producer before its
                            // method/function result contract is frozen.
                            self.expected_expression(declaration.initializer(), inferred.clone())?
                        } else {
                            self.expression(declaration.initializer())?
                        };
                        let concrete_erased_call = inferred == Type::Dyn
                            && self.ty(declaration.initializer()).ok() != Some(Type::Dyn)
                            && init.ty() != Type::Dyn
                            && self.dynamic_erasure_reason(&init.ty()).is_none();
                        let ty = if self.call_record_storage(&init.ty(), &inferred)
                            || concrete_erased_call
                        {
                            init.ty()
                        } else {
                            inferred.clone()
                        };
                        let init = self.coerce(init, ty.clone(), declaration.initializer())?;
                        (ty, init)
                    } else if self.declared(declaration).is_none()
                        && declaration.type_().is_nil()
                        && matches!(
                            source_initializer.kind(),
                            SyntaxKind::PropertyAccessExpression
                                | SyntaxKind::ElementAccessExpression
                        )
                    {
                        let init = self.expression(source_initializer)?;
                        if matches!(init, Expr::RecordKeyGet { .. })
                            || (source_initializer.kind() == SyntaxKind::ElementAccessExpression
                                && (init.ty() == Type::Dyn || self.optional_storage(&init.ty())))
                        {
                            // An inferred slot retains an index lookup's actual
                            // owning ABI (including dynamic/undefined), even if
                            // the checker projects a different flow type.
                            // A mutable JS lookup may subsequently hold values
                            // outside the initial string/undefined union.
                            let ty = if flags.intersects(NodeFlags::LET)
                                && parameter_abi::is_javascript(declaration)
                                && self.optional_storage(&init.ty())
                            {
                                Type::Dyn
                            } else {
                                init.ty()
                            };
                            let init = self.coerce(init, ty.clone(), source_initializer)?;
                            self.var_types.insert(symbol, ty.clone());
                            self.var_defined.remove(&symbol);
                            (ty, init)
                        } else {
                            let ty = storage?;
                            let init = self.coerce(init, ty.clone(), declaration.initializer())?;
                            (ty, init)
                        }
                    } else {
                        let ty = storage?;
                        let init =
                            self.expected_expression(declaration.initializer(), ty.clone())?;
                        (ty, init)
                    };
                    // An indexed read can cross a call boundary with a narrower
                    // checker view than its actual result. Preserve absence in
                    // the inferred JS slot until a consumer tests the value.
                    let (ty, init) = match init {
                        Expr::UnionNarrow { value, .. }
                            if source_initializer.kind() == SyntaxKind::CallExpression
                                && node.parent().kind() != SyntaxKind::SourceFile
                                && flags.intersects(NodeFlags::CONST)
                                && declaration.type_().is_nil()
                                && parameter_abi::is_javascript(declaration)
                                && matches!(ty, Type::String | Type::F64 | Type::Bool)
                                && self.presence_storage(&value.ty()) =>
                        {
                            let ty = value.ty();
                            self.var_types.insert(symbol, ty.clone());
                            self.var_defined.remove(&symbol);
                            (ty, *value)
                        }
                        init => (ty, init),
                    };
                    // `const dictionary = undefined` (ssh2's zlib): no
                    // unit-typed native slot exists; hold the boxed undefined.
                    let (mut ty, init) = if matches!(ty, Type::Undefined | Type::Void) {
                        let init = self.coerce(init, Type::Dyn, declaration)?;
                        (Type::Dyn, init)
                    } else {
                        (ty, init)
                    };
                    if ty != init.ty() && self.indexed_json_union_views(&init.ty(), &ty) {
                        // A declaration view may re-intern the same recursive
                        // JSON graph. The local owns the initializer's tags;
                        // consumers retain their checker view independently.
                        ty = init.ty();
                    }
                    if ty != init.ty()
                        && parameter_abi::is_javascript(declaration)
                        && self.call_record_storage(&init.ty(), &ty)
                    {
                        // A JSDoc view can declare the post-initialization
                        // object type while the literal owns a real nullish
                        // sentinel. Keep that owning record ABI in the local;
                        // typed consumers use the ordinary checked view.
                        ty = init.ty();
                    }
                    if ty != init.ty() {
                        return Err(self.refuse(
                            declaration,
                            &format!(
                                "declaration coercion is not ported: initializer {:?}, storage {ty:?}",
                                init.ty()
                            ),
                        ));
                    }
                    if self.presence_storage(&ty) {
                        self.var_types.entry(symbol).or_insert_with(|| ty.clone());
                    }
                    if self.var_types.contains_key(&symbol) {
                        self.var_assignment_fact(symbol, &init);
                    }
                    if node.parent().kind() == SyntaxKind::SourceFile {
                        let binding =
                            self.module_binding(name, ty, !flags.intersects(NodeFlags::CONST));
                        let init = if binding.r#type == init.ty() {
                            init
                        } else {
                            // Module inventory can preserve a concrete checker
                            // record while `as const satisfies` lowers through
                            // Dyn. Publish a checked view into the predeclared
                            // cell without copying or changing object identity.
                            self.coerce(init, binding.r#type.clone(), declaration.initializer())?
                        };
                        if binding.r#type != init.ty() {
                            let binding_layout = match &binding.r#type {
                                Type::Record { shape_id } => {
                                    format!("{:?}", self.records[*shape_id])
                                }
                                ty => format!("{ty:?}"),
                            };
                            let initializer_type = init.ty();
                            let initializer_layout = match &initializer_type {
                                Type::Record { shape_id } => {
                                    format!("{:?}", self.records[*shape_id])
                                }
                                ty => format!("{ty:?}"),
                            };
                            return Err(self.refuse(
                                declaration,
                                &format!(
                                    "module binding layout {binding_layout} differs from initializer {initializer_layout}"
                                ),
                            ));
                        }
                        out.push(Stmt::Assign {
                            local_id: binding.id,
                            initializes_global: true,
                            value: init,
                            loc: self.loc(declaration),
                        });
                        continue;
                    }
                    let local = Local {
                        id: format!("v{}", self.locals.len()),
                        name: name.text().into(),
                        r#type: ty,
                        mutable: !flags.intersects(NodeFlags::CONST),
                        boxed: false,
                    };
                    let symbol = self.checker.get_symbol_at_location(name, false);
                    self.bindings.insert(symbol.0, local.clone());
                    self.locals.push(local.clone());
                    out.push(Stmt::VarDecl {
                        local_id: local.id,
                        init,
                        loc: self.loc(declaration),
                    });
                }
                return Ok(out);
            }
            SyntaxKind::ExpressionStatement
                if node.expression().kind() == SyntaxKind::AwaitExpression
                    && (self.protected_linear_body(node.parent()) || self.is_async_function) =>
            {
                let awaited = node.expression();
                let awaited_type = self.checker.get_type_at_location(awaited);
                let never = self
                    .checker
                    .ty(awaited_type)
                    .flags
                    .intersects(TypeFlags::NEVER);
                let result = match self.ty(awaited) {
                    Ok(result) => result,
                    // `await rejectOnly()` has type `never`; resume with the
                    // Promise<never> payload ABI. No fulfilled value exists.
                    Err(_) if never => Type::Void,
                    Err(_) if self.standard_promise_all_call(awaited.expression()) => Type::Dyn,
                    Err(error) => return Err(error),
                };
                Stmt::Expression {
                    expr: self.terminal_await(awaited, &result)?,
                    loc,
                }
            }
            SyntaxKind::ExpressionStatement => {
                match self.effect_statement(node.expression(), node) {
                    Err(error) => Stmt::Expression {
                        expr: self.erased_fallback(node.expression(), error)?,
                        loc: self.loc(node),
                    },
                    Ok(statement) => statement,
                }
            }
            SyntaxKind::IfStatement => self.var_if(node)?,
            _ => return Err(self.refuse(node, "statement is not ported")),
        };
        Ok(vec![stmt])
    }
    pub(super) fn effect_statement(
        &mut self,
        expression: Node,
        node: Node,
    ) -> Result<Stmt, String> {
        let loc = self.loc(node);
        // `Error.call(this)` in an ES5 error constructor (js-yaml's
        // YAMLException): the call builds a fresh Error and leaves `this`
        // untouched, so a discarded result only evaluates its arguments.
        if expression.kind() == SyntaxKind::CallExpression
            && expression.expression().kind() == SyntaxKind::PropertyAccessExpression
            && matches!(expression.expression().name().text(), "call" | "apply")
            && expression.expression().expression().kind() == SyntaxKind::Identifier
            && matches!(
                expression.expression().expression().text(),
                "Error"
                    | "TypeError"
                    | "RangeError"
                    | "SyntaxError"
                    | "ReferenceError"
                    | "EvalError"
                    | "URIError"
            )
            && commonjs::ambient(self.checker, expression.expression().expression())
        {
            let mut body = Vec::new();
            for argument in expression.arguments() {
                if !matches!(
                    argument.kind(),
                    SyntaxKind::ThisKeyword
                        | SyntaxKind::Identifier
                        | SyntaxKind::StringLiteral
                        | SyntaxKind::NumericLiteral
                ) {
                    body.push(self.effect_statement(argument, node)?);
                }
            }
            return Ok(Stmt::Block { body, loc });
        }
        Ok(
            if expression.kind() == SyntaxKind::BinaryExpression
                && expression.operator_token().kind() == SyntaxKind::EqualsToken
            {
                if let Some(stmt) = self.process_env_assignment(expression)? {
                    return Ok(stmt);
                }
                if let Some(stmt) = self.process_exit_code_assignment(expression)? {
                    return Ok(stmt);
                }
                if expression.left().kind() == SyntaxKind::ElementAccessExpression {
                    return self.dictionary_set(expression);
                }
                if primitives::primitive_source(expression.left()).kind()
                    == SyntaxKind::ArrayLiteralExpression
                {
                    return Ok(Stmt::Expression {
                        expr: self.array_assignment_expression(expression)?,
                        loc,
                    });
                }
                if expression.left().kind() == SyntaxKind::PropertyAccessExpression {
                    if let Some(stmt) = self.class_prototype_data_set(expression)? {
                        return Ok(stmt);
                    }
                    if let Some(value) = self.regex_set(expression)? {
                        return Ok(value);
                    }
                    if let Some(stmt) = self.class_set(expression)? {
                        return Ok(stmt);
                    }
                    return self.record_set(expression);
                }
                if expression.left().kind() != SyntaxKind::Identifier {
                    return Err(self.refuse(expression, "only local assignment is ported"));
                }
                if self.enum_type(expression.left()).is_some() {
                    return Err(
                        self.refuse(expression, "enum namespace reassignment is not ported")
                    );
                }
                let symbol = self.symbol(expression.left());
                if self.native_namespaces.contains_key(&symbol) {
                    return Err(self.refuse(
                        expression,
                        "native namespace alias reassignment is not ported",
                    ));
                }
                let local = self.binding(expression.left())?;
                if !local.mutable {
                    return Err(self.refuse(
                        expression,
                        &format!(
                            "assignment to an immutable binding is not ported ({} {}, {:?})",
                            local.id, local.name, local.r#type
                        ),
                    ));
                }
                if local.r#type == Type::Caught || self.caught_aliases.contains_key(&symbol) {
                    return Err(self.refuse(expression, "catch binding reassignment is not ported"));
                }
                let symbol = self.symbol(expression.left());
                let target = if self.absence_assignments.contains(&symbol) {
                    local.r#type.clone()
                } else {
                    self.var_types
                        .get(&symbol)
                        .cloned()
                        .unwrap_or_else(|| local.r#type.clone())
                };
                let value = self.expected_expression(expression.right(), target)?;
                let value = self.coerce(value, local.r#type.clone(), expression)?;

                if self.var_types.contains_key(&symbol) {
                    self.var_assignment_fact(symbol, &value);
                }
                Stmt::Assign {
                    local_id: local.id,
                    initializes_global: false,
                    value,
                    loc,
                }
            } else {
                let expr = self.expression(expression)?;
                if matches!(expr, Expr::UnitLit { .. }) {
                    // `undefined;` has nothing to evaluate.
                    return Ok(Stmt::Block {
                        body: Vec::new(),
                        loc,
                    });
                }
                Stmt::Expression { expr, loc }
            },
        )
    }
    /// The standard error constructor behind `X.prototype` or
    /// `globalThis.X.prototype`. The checker types these reads as error
    /// instances, but each value is an ordinary prototype object.
    fn error_prototype_owner(&mut self, node: Node) -> Option<&'static str> {
        if node.kind() != SyntaxKind::PropertyAccessExpression || node.name().text() != "prototype"
        {
            return None;
        }
        let owner = node.expression();
        let name = match owner.kind() {
            SyntaxKind::Identifier if commonjs::ambient(self.checker, owner) => owner.text(),
            SyntaxKind::PropertyAccessExpression
                if owner.expression().kind() == SyntaxKind::Identifier
                    && matches!(owner.expression().text(), "globalThis" | "global")
                    && commonjs::ambient(self.checker, owner.expression()) =>
            {
                owner.name().text()
            }
            _ => return None,
        };
        [
            "Error",
            "TypeError",
            "RangeError",
            "SyntaxError",
            "ReferenceError",
            "EvalError",
            "URIError",
            "AggregateError",
        ]
        .into_iter()
        .find(|candidate| *candidate == &*name)
    }

    fn error_constructor_prototype(&mut self, node: Node) -> Result<Option<Expr>, String> {
        // `Object.create(Error.prototype)` (js-yaml's YAMLException).
        let Some(name) = self.error_prototype_owner(node) else {
            return Ok(None);
        };
        if name == "Error" {
            return Ok(Some(Expr::LibCall {
                r#fn: "dyn.errorPrototype".into(),
                args: vec![],
                r#type: Type::Dyn,
                loc: self.loc(node),
            }));
        }
        let owner = self.expression(node.expression())?;
        let owner = self.coerce(owner, Type::Dyn, node.expression())?;
        let key = Expr::StrLit {
            value: "prototype".into(),
            r#type: Type::String,
            loc: self.loc(node),
        };
        Ok(Some(self.dynamic_get(node, owner, key)))
    }

    fn expression(&mut self, node: Node) -> Result<Expr, String> {
        if node.is_nil() {
            return Err("JSRN9001: frontend received an absent expression node".into());
        }
        if let Some(value) = self.error_constructor_prototype(node)? {
            return Ok(value);
        }
        if std::env::var("JS_RUST_TRACE_EXPRESSIONS")
            .is_ok_and(|filter| filter == "1" || self.file.replace('\\', "/").contains(&filter))
        {
            eprintln!(
                "js-rust: lowering expression {:?} at {}:{}..{}",
                node.kind(),
                self.file,
                node.pos(),
                node.end()
            );
        }
        let erased = self.erased_operations.borrow().get(&node) == Some(&true);
        let value = if erased {
            Err(self.refuse(node, "typed operation was refused before"))
        } else {
            self.expression_inner(node)
        };
        let value = match value {
            Err(error) => {
                let value = self.erased_fallback(node, error);
                if value.is_ok()
                    && matches!(
                        node.kind(),
                        SyntaxKind::CallExpression | SyntaxKind::NewExpression
                    )
                {
                    self.var_call_effects();
                }
                return value;
            }
            value => value,
        };
        // A constructed instance whose class graph owns symbol-keyed members
        // (`new Error()` beside undici's Error subclasses, in asn1) can be
        // erased by any consumer: install its receiver-explicit descriptors
        // now, before an immutable coercion asks whether it may be boxed.
        if node.kind() == SyntaxKind::NewExpression
            && let Ok(constructed) = &value
            && let Type::Object { class_name } = constructed.ty()
            && self.classes.has_symbol_surface(&class_name)
        {
            self.materialize_erased_symbol_methods(&constructed.ty())?;
        }
        let value = value.and_then(|value| {
            // A discarded value needs no checker projection: inserting a
            // dynamic type check here can throw after a successful JS call.
            let mut consumer = node.parent();
            while matches!(
                consumer.kind(),
                SyntaxKind::ParenthesizedExpression
                    | SyntaxKind::AsExpression
                    | SyntaxKind::TypeAssertionExpression
                    | SyntaxKind::SatisfiesExpression
                    | SyntaxKind::NonNullExpression
            ) {
                consumer = consumer.parent();
            }
            let live_dynamic_callee = consumer.kind() == SyntaxKind::CallExpression
                && consumer.expression() == node
                && (matches!(&value, Expr::FieldGet { r#type: Type::Dyn, .. })
                    || matches!(&value, Expr::DynFrom { value: field, .. }
                        if matches!(field.as_ref(), Expr::FieldGet { .. })
                            && matches!(field.ty(), Type::Union { union_id }
                                if self.unions[union_id].arms.iter().any(|arm| matches!(arm, Type::Func { .. })))));
            let ambient_fetch_call = node.kind() == SyntaxKind::CallExpression
                && node.expression().kind() == SyntaxKind::Identifier
                && node.expression().text() == "fetch"
                && {
                    let symbol = self.symbol(node.expression());
                    self.ambient_reference(symbol)
                };
            // Expr::Call carries the compiler-owned ABI of a known source
            // function. If that ABI is deliberately erased, a checker's
            // inferred view of an unchecked JavaScript body must not silently
            // replace it (for example a generic .d.ts contract beside a JS
            // class field initially inferred as undefined). Explicit expected
            // contexts still install a checked view through expected_expression.
            let erased_registered_call =
                matches!(&value, Expr::Call { r#type: Type::Dyn, .. });
            let erased_callable_call = matches!(&value, Expr::CallValue { r#type: Type::Dyn, .. });
            let owning_dynamic_call = matches!(&value, Expr::DynCall { r#type: Type::Dyn, .. });
            let owning_optional_array_mutation = node.kind() == SyntaxKind::CallExpression
                && node.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
                && node.expression().kind() == SyntaxKind::PropertyAccessExpression
                && matches!(node.expression().name().text(), "push" | "unshift");
            // With unchecked indexed access, TypeScript can report a
            // primitive for items[i]?.field even when the element is absent.
            // Preserve the undefined branch of the lowered optional read.
            let optional_index_read = (node.kind() == SyntaxKind::PropertyAccessExpression
                && node.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
                && node.expression().kind() == SyntaxKind::ElementAccessExpression)
                || (node.kind() == SyntaxKind::ElementAccessExpression
                    && parameter_abi::is_javascript(node)
                    && matches!(&value, Expr::DynKeyGet { .. })
                    // An indexed read on a dynamic JS value can return undefined,
                    // even when the declarations claim every slot is filled.
                    && node.argument_expression().kind() == SyntaxKind::NumericLiteral);
            let owning_dynamic_array_search = matches!(
                &value,
                Expr::DynInvoke { method, r#type: Type::Dyn, .. } if method == "indexOf"
            );
            let owning_dynamic_string_match = matches!(
                &value,
                Expr::DynInvoke { method, r#type: Type::Dyn, .. } if method == "match"
            );
            let owning_receiver_call = matches!(
                &value,
                Expr::DynInvoke { method, r#type: Type::Dyn, .. }
                    if matches!(method.as_str(), "call" | "apply" | "bind")
            );
            let owning_prototype_value = node.kind() == SyntaxKind::PropertyAccessExpression
                && self.javascript_prototype_value_candidate(node);
            let owning_tls_metadata = matches!(
                &value,
                Expr::DynInvoke { method, r#type: Type::Dyn, .. }
                    if matches!(method.as_str(), "getProtocol" | "getCipher" | "getPeerCertificate")
            ) && node.kind() == SyntaxKind::CallExpression
                && node.expression().kind() == SyntaxKind::PropertyAccessExpression
                && self.net_socket_type(node.expression().expression());
            // `stack.slice(2)` on a `string & any[]` receiver: no checker view
            // selects the member that runs.
            let owning_intersection_call = node.kind() == SyntaxKind::CallExpression
                && value.ty() == Type::Dyn
                && self.intersection_receiver_call(node);
            if value.ty() == Type::Dyn
                && !owning_intersection_call
                && !self.bytes_named_key_value(node, &mut HashSet::new())
                && !live_dynamic_callee
                && !ambient_fetch_call
                && !erased_registered_call
                && !erased_callable_call
                && !owning_dynamic_call
                && !owning_optional_array_mutation
                && !optional_index_read
                && !owning_dynamic_array_search
                && !owning_dynamic_string_match
                && !owning_receiver_call
                && !owning_prototype_value
                && !owning_tls_metadata
                && !self.native_computed_symbol_result_call(node)
                && !self.erased_regex_exec(node)
                && !(node.kind() == SyntaxKind::PropertyAccessExpression
                    && matches!(node.name().text(), "splice" | "join" | "toString")
                    && parameter_abi::is_javascript(node)
                    && matches!(&value, Expr::DynKeyGet { .. }))
                && !self.timer_optional_method_value(node)
                && !self.native_reflect_dynamic_result_call(node)
                && !self.byte_subclass_species_call(node)
                && !self.bind_intrinsic_value(node, &mut HashSet::new())
                && !(node.kind() == SyntaxKind::ElementAccessExpression
                    && self.represented_symbol_value(node.argument_expression()))
                && consumer.kind() != SyntaxKind::ExpressionStatement
                && !function_properties::owning_read(&value)
                && matches!(
                    node.kind(),
                    SyntaxKind::CallExpression
                        | SyntaxKind::PropertyAccessExpression
                        | SyntaxKind::ElementAccessExpression
                )
                && let Ok(target) = self.ty(node)
                && !matches!(
                    target,
                    Type::Dyn | Type::Null | Type::Undefined | Type::Void
                )
                // A function with properties is one live value in JavaScript;
                // a record made of its parts would not be that function.
                && !(matches!(target, Type::Record { shape_id }
                        if self.callables.contains_key(&shape_id))
                    && parameter_abi::is_javascript(node))
                && !(matches!(
                    node.kind(),
                    SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
                ) && matches!(
                    target,
                    Type::Record { .. }
                        | Type::Array { .. }
                        | Type::Map { .. }
                        | Type::Union { .. }
                ))
            {
                return self.coerce(value, target, node);
            }
            Ok(value)
        });
        if matches!(
            node.kind(),
            SyntaxKind::CallExpression | SyntaxKind::NewExpression
        ) && !matches!(&value, Ok(Expr::Intrinsic { .. } | Expr::BytesNew { .. }))
            && !matches!(&value, Ok(Expr::LibCall { r#fn, .. }) if r#fn == "buffer.alloc")
        {
            self.var_call_effects();
        }
        value
    }

    fn expression_inner(&mut self, node: Node) -> Result<Expr, String> {
        let unported_member = match node.kind() {
            SyntaxKind::PropertyAccessExpression => self.unported_namespace_members.get(&node),
            SyntaxKind::CallExpression => self.unported_namespace_members.get(&node.expression()),
            _ => None,
        };
        if let Some(name) = unported_member.cloned() {
            let loc = self.loc(node);
            return Ok(Expr::LibCall {
                r#fn: "dyn.unportedConstruct".into(),
                args: vec![Expr::DynFrom {
                    value: Box::new(Expr::StrLit {
                        value: name,
                        r#type: Type::String,
                        loc: loc.clone(),
                    }),
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                }],
                r#type: Type::Dyn,
                loc,
            });
        }
        if node.kind() == SyntaxKind::DeleteExpression {
            return self.delete_expression(node);
        }
        if let Some(value) = self.disguised_require_call(node)? {
            return Ok(value);
        }
        // Direct calls and new Function share the ahead-of-time lookup.
        // Preserve argument effects even for unsupported call conventions.
        if node.kind() == SyntaxKind::CallExpression {
            let callee = primitives::primitive_source(node.expression());
            if let Some(value) = self.direct_eval(node)? {
                return Ok(value);
            }
            let direct = self.standard_function_constructor_origin(callee, &mut HashSet::new());
            let applied = callee.kind() == SyntaxKind::PropertyAccessExpression
                && matches!(callee.name().text(), "apply" | "call")
                && self
                    .standard_function_constructor_origin(callee.expression(), &mut HashSet::new());
            if direct || applied {
                return self.function_constructor(node, direct);
            }
        }
        if optional_access::is_access(node) {
            return self.optional_access(node);
        }
        if node.kind() == SyntaxKind::CallExpression
            && node.flags().intersects(NodeFlags::OPTIONAL_CHAIN)
        {
            return self.optional_access(node);
        }
        if let Some(value) = self.dynamic_import_property(node)? {
            return Ok(value);
        }
        if node.kind() == SyntaxKind::PropertyAccessExpression
            && node.expression().kind() == SyntaxKind::PropertyAccessExpression
            && node.expression().name().text() == "prototype"
            && let constructor = node.expression().expression()
            && constructor.kind() == SyntaxKind::Identifier
            && matches!(
                constructor.text(),
                "WeakMap" | "WeakSet" | "WeakRef" | "Symbol" | "BigInt"
            )
            && self.standard_constructor_typeof(constructor)
        {
            let object = self.expression(constructor)?;
            let key = |name: &str| Expr::StrLit {
                value: name.into(),
                r#type: Type::String,
                loc: self.loc(node),
            };
            let proto = self.dynamic_get(node.expression(), object, key("prototype"));
            return Ok(self.dynamic_get(node, proto, key(node.name().text())));
        }
        if let Some(value) = self.boxed_get(node)? {
            return Ok(value);
        }
        if let Some(value) = self.regex_capture_get(node)? {
            return Ok(value);
        }
        if let Some(value) = self.standard_function_value(node)? {
            self.name_standard_function(&value, node);
            return Ok(value);
        }
        if let Some(value) = self.object_prototype_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.number_predicate_value(node)? {
            self.name_standard_function(&value, node);
            return Ok(value);
        }
        if let Some(value) = self.number_parser_value(node)? {
            self.name_standard_function(&value, node);
            return Ok(value);
        }
        if let Some(value) = self.json_function_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.bun_builtin_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.child_builtin_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.native_function_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.child_property(node)? {
            return Ok(value);
        }
        if let Some(value) = self.module_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.commonjs_value(node)? {
            return Ok(value);
        }
        if let Some(value) = self.process_read(node)? {
            return Ok(value);
        }
        if let Some(value) = self.native_property_read(node) {
            return Ok(value);
        }
        if let Some(value) = self.namespace_reference(node)? {
            return Ok(value);
        }
        if let Some(value) = self.namespace_property(node)? {
            return Ok(value);
        }
        let loc = self.loc(node);
        match node.kind() {
            SyntaxKind::YieldExpression => {
                let Some(channels) = self.generator.clone() else {
                    return Err(self.refuse(node, "yield outside a represented generator"));
                };
                if self.is_async_function {
                    return self.async_generator_yield(node, channels);
                }
                if !node.asterisk_token().is_nil() {
                    let source = node.expression();
                    let checked = self.ty(source).ok();
                    let contextual_array = Type::Array {
                        elem: Box::new(channels.yield_type.clone()),
                    };
                    let mut delegate = self.expression(source)?;
                    if delegate.ty() == Type::Dyn {
                        delegate = match checked {
                            Some(array @ Type::Array { .. }) => {
                                self.expected_expression(source, array)?
                            }
                            Some(Type::Dyn) if source.kind() == SyntaxKind::CallExpression => {
                                // Published JavaScript often exposes an iterable
                                // producer as `any` even though its closed-world
                                // implementation returns an array. The enclosing
                                // yield channel supplies the item ABI; retain one
                                // checked array view and delegate its live iterator.
                                self.expected_expression(source, contextual_array)?
                            }
                            _ => delegate,
                        };
                    }
                    if delegate.ty() == Type::Dyn
                        && self.dynamic_erasure_reason(&Type::Dyn).is_none()
                    {
                        // `yield* generator` over an erased iterable (graphql's
                        // Queue batches): the checked generator view drives the
                        // value's own iterator protocol, forwarding next, return
                        // and throw.
                        let next_type = if channels.next_type == Type::Dyn {
                            Type::Dyn
                        } else {
                            Type::Undefined
                        };
                        delegate = self.coerce(
                            delegate,
                            Type::Generator {
                                r#async: false,
                                yield_type: Box::new(Type::Dyn),
                                return_type: Box::new(Type::Dyn),
                                next_type: Box::new(next_type),
                            },
                            source,
                        )?;
                    }
                    if let Type::Array { elem } = delegate.ty() {
                        delegate = Expr::LibCall {
                            r#fn: "array.generator".into(),
                            args: vec![delegate],
                            r#type: Type::Generator {
                                r#async: false,
                                yield_type: elem,
                                return_type: Box::new(Type::Void),
                                next_type: Box::new(Type::Undefined),
                            },
                            loc: self.loc(source),
                        };
                    }
                    let delegate_type = delegate.ty();
                    let Type::Generator {
                        r#async: false,
                        yield_type,
                        return_type,
                        next_type,
                    } = delegate_type
                    else {
                        return Err(self.refuse(
                            node.expression(),
                            &format!(
                                "yield* requires a synchronous represented generator, got {delegate_type:?}"
                            ),
                        ));
                    };
                    let unit_compatible = |left: &Type, right: &Type| {
                        left == right
                            || (matches!(left, Type::Void | Type::Undefined)
                                && matches!(right, Type::Void | Type::Undefined))
                    };
                    if !(unit_compatible(&yield_type, &channels.yield_type)
                        || channels.yield_type == Type::Dyn
                        || *yield_type == Type::Dyn)
                        || !(matches!(*next_type, Type::Void | Type::Undefined)
                            || unit_compatible(&next_type, &channels.next_type))
                        || !matches!(*next_type, Type::Dyn | Type::Void | Type::Undefined)
                    {
                        return Err(self.refuse(
                            node,
                            &format!(
                                "yield* delegate channels do not match the enclosing generator (delegate yield={yield_type:?}, next={next_type:?}; outer yield={:?}, next={:?})",
                                channels.yield_type, channels.next_type
                            ),
                        ));
                    }
                    let target = self.ty(node)?;
                    let delegated_type = if unit_compatible(&return_type, &target) {
                        target.clone()
                    } else {
                        (*return_type).clone()
                    };
                    let delegated = Expr::YieldStar {
                        generator: Box::new(delegate),
                        r#type: delegated_type,
                        loc: loc.clone(),
                    };
                    let mut consumer = node.parent();
                    while matches!(
                        consumer.kind(),
                        SyntaxKind::ParenthesizedExpression
                            | SyntaxKind::AsExpression
                            | SyntaxKind::TypeAssertionExpression
                            | SyntaxKind::SatisfiesExpression
                            | SyntaxKind::NonNullExpression
                    ) {
                        consumer = consumer.parent();
                    }
                    if consumer.kind() == SyntaxKind::ExpressionStatement {
                        return Ok(delegated);
                    }
                    return self.coerce(delegated, target, node);
                }
                if node.expression().is_nil() {
                    return Err(self.refuse(node, "bare yield requires an undefined yield channel"));
                }
                let value = self.expected_expression(node.expression(), channels.yield_type)?;
                let result = if channels.next_type == Type::Undefined {
                    Type::Void
                } else {
                    channels.next_type
                };
                Ok(Expr::Yield {
                    value: Box::new(value),
                    awaited: false,
                    r#type: result,
                    loc,
                })
            }
            SyntaxKind::AwaitExpression => {
                let async_generator = self.generator.is_some() && self.is_async_function;
                let simple_local = self.simple_await_local(node);
                if async_generator || simple_local || self.is_async_function {
                    // `await neverSettlesNormally()` has type `never`: the
                    // operand can only reject. Resume with the Promise<never>
                    // payload ABI (Void); no fulfilled value is observable.
                    let awaited = self.checker.get_type_at_location(node);
                    let never = self.checker.ty(awaited).flags.intersects(TypeFlags::NEVER);
                    let result = if never {
                        Type::Void
                    } else if self.async_iterator_resume(node.expression()) {
                        // User iterators can return ordinary objects without
                        // the checker's IteratorResult union tags.
                        Type::Dyn
                    } else {
                        self.ty(node)?
                    };
                    if simple_local
                        && !matches!(
                            result,
                            Type::Dyn
                                | Type::F64
                                | Type::String
                                | Type::Record { .. }
                                | Type::Object { .. }
                        )
                    {
                        return Err(self.refuse(
                            node,
                            "awaited local continuation result is not representable in its native frame",
                        ));
                    }
                    self.terminal_await(node, &result)
                } else {
                    Err(self.refuse(node, "await requires a represented async function"))
                }
            }
            SyntaxKind::ClassExpression => self.class_expression(node),
            SyntaxKind::NewExpression => {
                // `new CompressionStream(algorithm)` (Recker's compression
                // plugin browser branch): WHATWG compression streams are not
                // ported; construction throws JSR1031 when it runs.
                let callee = node.expression();
                if callee.kind() == SyntaxKind::Identifier
                    && matches!(callee.text(), "CompressionStream" | "DecompressionStream")
                {
                    let symbol = self.checker.get_symbol_at_location(callee, false);
                    let ambient = symbol.0 != 0
                        && self
                            .checker
                            .sym(symbol)
                            .declarations
                            .iter()
                            .all(|declaration| {
                                !declaration.is_nil()
                                    && is_declaration(
                                        &source_file_info(get_source_file_of_node(*declaration))
                                            .file_name,
                                    )
                            });
                    if ambient {
                        let name = callee.text().to_string();
                        return self.unported_call_when_run(node, &name);
                    }
                }
                if self.unavailable_intl_segmenter_origin(node.expression(), &mut HashSet::new()) {
                    let result_type = self.ty(node)?;
                    let stmts = node
                        .arguments()
                        .into_iter()
                        .map(|argument| {
                            Ok(Stmt::Expression {
                                expr: self.expected_expression(argument, Type::Dyn)?,
                                loc: self.loc(argument),
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    return Ok(Expr::Sequence {
                        stmts,
                        result: Box::new(Expr::Intrinsic {
                            name: "global.intlSegmenterUnavailable".into(),
                            args: vec![],
                            r#type: result_type.clone(),
                            loc: loc.clone(),
                        }),
                        r#type: result_type,
                        loc,
                    });
                }
                if self.null_object_constructor(node.expression()) {
                    if !node.arguments().is_empty() {
                        return Err(
                            self.refuse(node, "null-object constructor requires zero arguments")
                        );
                    }
                    let constructor = self.expression(node.expression())?;
                    let constructor = self.coerce(constructor, Type::Dyn, node.expression())?;
                    return Ok(Expr::Intrinsic {
                        name: "object.constructNull".into(),
                        args: vec![constructor],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if let Some(value) = self.sqlite_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.inspector_session_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.net_constructor(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_hash_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.promise_new_expected(node, None)? {
                    return Ok(value);
                }
                if let Some(value) = self.proxy_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.weak_reference_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.transform_stream_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.readable_stream_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.text_decoder_stream_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.headers_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.fetch_constructor(node)? {
                    return Ok(value);
                }
                if node.expression().kind() == SyntaxKind::Identifier
                    && node.expression().text() == "FormData"
                {
                    let symbol = self.symbol(node.expression());
                    let ambient_global = self.ambient_reference(symbol);
                    if ambient_global {
                        if !parameter_abi::is_javascript(node) && !node.arguments().is_empty() {
                            return Err(self.refuse(
                                node,
                                "FormData construction from a form element is not ported",
                            ));
                        }
                        return Ok(Expr::Intrinsic {
                            name: "formData.new".into(),
                            args: self.dynamic_call_arguments(node)?,
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                if node.expression().kind() == SyntaxKind::Identifier
                    && node.expression().text() == "Blob"
                {
                    let symbol = self.symbol(node.expression());
                    let ambient_global = self.ambient_reference(symbol);
                    if ambient_global {
                        if node.arguments().len() > 2 {
                            return Err(
                                self.refuse(node, "Blob constructor accepts at most two arguments")
                            );
                        }
                        let mut args = Vec::with_capacity(2);
                        for index in 0..2 {
                            let value = if index < node.arguments().len() {
                                let argument = node.arguments().get(index);
                                self.expected_expression(argument, Type::Dyn)?
                            } else {
                                let value = Expr::UnitLit {
                                    unit: "undefined",
                                    r#type: Type::Undefined,
                                    loc: loc.clone(),
                                };
                                self.coerce(value, Type::Dyn, node)?
                            };
                            args.push(value);
                        }
                        return Ok(Expr::Intrinsic {
                            name: "blob.new".into(),
                            args,
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                if node.expression().kind() == SyntaxKind::Identifier
                    && node.expression().text() == "File"
                {
                    let symbol = self.symbol(node.expression());
                    let ambient_global = self.ambient_reference(symbol);
                    if ambient_global {
                        if !(2..=3).contains(&node.arguments().len()) {
                            return Err(self.refuse(
                                node,
                                "File constructor requires parts, name, and optional options",
                            ));
                        }
                        let mut args = node
                            .arguments()
                            .into_iter()
                            .map(|argument| self.expected_expression(argument, Type::Dyn))
                            .collect::<Result<Vec<_>, _>>()?;
                        if args.len() == 2 {
                            let value = Expr::UnitLit {
                                unit: "undefined",
                                r#type: Type::Undefined,
                                loc: loc.clone(),
                            };
                            args.push(self.coerce(value, Type::Dyn, node)?);
                        }
                        return Ok(Expr::Intrinsic {
                            name: "file.new".into(),
                            args,
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                if node.expression().kind() == SyntaxKind::Identifier
                    && node.expression().text() == "WritableStream"
                {
                    let symbol = self.symbol(node.expression());
                    let ambient_global = self.ambient_reference(symbol);
                    if ambient_global {
                        if node.arguments().len() > 1 {
                            return Err(self.refuse(
                                node,
                                "WritableStream constructor accepts one underlying sink",
                            ));
                        }
                        let source = if node.arguments().is_empty() {
                            let value = Expr::UnitLit {
                                unit: "undefined",
                                r#type: Type::Undefined,
                                loc: loc.clone(),
                            };
                            self.coerce(value, Type::Dyn, node)?
                        } else {
                            self.expected_expression(node.arguments().get(0), Type::Dyn)?
                        };
                        return Ok(Expr::Intrinsic {
                            name: "web.writableStreamNew".into(),
                            args: vec![source],
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                if node.expression().kind() == SyntaxKind::Identifier && {
                    let symbol = self.symbol(node.expression());
                    self.primitive_symbol(symbol, "Array", None)
                } {
                    return self.array_constructor_call(node);
                }
                if let Some(value) = self.date_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.array_buffer_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.data_view_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.bytes_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.codec_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.string_decoder_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.regex_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.url_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.search_params_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.abort_controller_new(node)? {
                    return Ok(value);
                }
                if self.standard_function_constructor_origin(node.expression(), &mut HashSet::new())
                {
                    return self.function_constructor(node, true);
                }
                if parameter_abi::is_javascript(node)
                    && self.standard_buffer_value(node.expression())
                {
                    // The deprecated `new Buffer(value)` (buffer-from's legacy
                    // branch, unreachable when Buffer.from exists): arguments
                    // are evaluated, then construction throws JSR1031.
                    let mut stmts = Vec::new();
                    for argument in node.arguments().into_iter() {
                        let value = self.expression(argument)?;
                        stmts.push(Stmt::Expression {
                            expr: value,
                            loc: self.loc(argument),
                        });
                    }
                    let refusal = Expr::LibCall {
                        r#fn: "dyn.unportedConstruct".into(),
                        args: vec![Expr::DynFrom {
                            value: Box::new(Expr::StrLit {
                                value: "the deprecated new Buffer() constructor".into(),
                                r#type: Type::String,
                                loc: self.loc(node),
                            }),
                            r#type: Type::Dyn,
                            loc: self.loc(node),
                        }],
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    };
                    let result = self.ty(node).unwrap_or(Type::Dyn);
                    let refusal = self.coerce(refusal, result.clone(), node)?;
                    return Ok(Expr::Sequence {
                        stmts,
                        result: Box::new(refusal),
                        r#type: result,
                        loc: self.loc(node),
                    });
                }
                if let Ok(Type::Func { ret, .. }) = self.ty(node.expression())
                    && matches!(*ret, Type::Func { .. })
                {
                    // Function constructors that explicitly return a callable
                    // use that object as the result of `new`. Lowering the
                    // invocation through the same typed ABI preserves this
                    // standard JavaScript constructor rule without inventing
                    // a class identity for factory functions.
                    let value = self.call_value(node)?;
                    let result = self.ty(node)?;
                    return self.coerce(value, result, node);
                }
                if let Some(value) = self.class_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.dynamic_class_new(node)? {
                    return Ok(value);
                }
                match self.ty(node)? {
                    Type::Set { .. } => self.set_new(node, None),
                    Type::Map { .. } => self.map_new(node),
                    _ => Err(self.refuse(
                        node,
                        "constructor identity is not represented; dynamic construction is not ported",
                    )),
                }
            }
            SyntaxKind::ThisKeyword => self.this_expression(node),
            SyntaxKind::MetaProperty if node.keyword_token() == SyntaxKind::NewKeyword => {
                self.new_target(node)
            }
            SyntaxKind::RegularExpressionLiteral => self.regex_literal(node),
            SyntaxKind::ElementAccessExpression => {
                if let Some(value) = self.enum_get(node)? {
                    return Ok(value);
                }
                // `core.regexes[format]` (zod's hash formats): a computed read
                // from a module namespace observes the namespace object, so it
                // reads from its memoized export snapshot.
                let source = primitives::primitive_source(node.expression());
                let namespace_source = if source.kind() == SyntaxKind::Identifier {
                    source
                } else {
                    node.expression()
                };
                if let Some(namespace) = {
                    let id = self.checker.get_type_at_location(namespace_source);
                    self.namespace_value_type(id)
                } && let Some(snapshot) =
                    self.namespace_erased_value(namespace, namespace_source)?
                {
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return Ok(self.dynamic_get(node, snapshot, key));
                }
                let string_source = self.ty(source).is_ok_and(|ty| self.string_view(&ty));
                let checker_receiver = self.ty(node.expression()).ok();
                // An intersection assertion adds a type for a function's
                // symbol slot. It does not create a callable record or move
                // the descriptor off the original function.
                if source != node.expression()
                    && matches!(&checker_receiver, Some(Type::Record { shape_id })
                        if self.callables.contains_key(shape_id))
                    && self.represented_symbol_value(node.argument_expression())
                    && matches!(self.ty(source), Ok(Type::Func { .. }))
                {
                    let function = self.expression(source)?;
                    let function = self.coerce(function, Type::Dyn, source)?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return Ok(self.dynamic_get(node, function, key));
                }
                let open_dictionary_view = matches!(
                    &checker_receiver,
                    Some(Type::Record { shape_id })
                        if self.records[*shape_id].index_value.is_some()
                );
                let dynamic_identifier = node.expression().kind() == SyntaxKind::Identifier
                    && self
                        .binding(node.expression())
                        .is_ok_and(|local| local.r#type == Type::Dyn);
                let obj = if string_source {
                    self.primitive_operand(node.expression())?
                } else if dynamic_identifier
                    || (open_dictionary_view && node.expression().kind() == SyntaxKind::Identifier)
                {
                    self.condition_value(node.expression())?
                } else {
                    self.expression(node.expression())?
                };
                let obj = self.live_member_receiver(node.expression(), obj);
                let represented_symbol_key =
                    self.represented_symbol_value(node.argument_expression());
                if represented_symbol_key
                    && matches!(obj.ty(), Type::Object { .. } | Type::Union { .. })
                {
                    // Unique-symbol slots are an owning expando surface. In
                    // checked JavaScript, flow projections for distinct symbol
                    // keys can be merged; do not narrow one slot through a
                    // sibling's function/record type before its use context.
                    let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return Ok(self.dynamic_get(node, obj, key));
                }
                if let Some(checker_view @ Type::Record { .. }) = checker_receiver
                    && open_dictionary_view
                    && !dynamic_identifier
                    && obj.ty() != checker_view
                {
                    // A structural `Record<string, unknown>` assertion is a
                    // dictionary view over the owning JavaScript value, not a
                    // request to rebuild heterogeneous storage as one closed
                    // Rust record. Dynamic lookup retains array/record
                    // identity and the ordinary null/undefined TypeError.
                    let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    let value = self.dynamic_get(node, obj, key);
                    let result = self.ty(node)?;
                    return self.coerce(value, result, node);
                }
                if self.is_data_view(&obj.ty()) {
                    return Err(self.refuse(node, "computed DataView properties are not ported"));
                }
                if self.string_view(&obj.ty()) {
                    return self.string_index(node, obj);
                }
                if self.array_view(&obj.ty())
                    && self
                        .literal_property_key(node.argument_expression())
                        .as_deref()
                        == Some("length")
                {
                    return self.array_length(node, obj);
                }
                if matches!(obj.ty(), Type::Object { .. }) {
                    return self.class_index_get(node, obj);
                }
                if matches!(obj.ty(), Type::Classval { .. })
                    && (parameter_abi::is_javascript(node)
                        || self.class_symbol_key(node.argument_expression()).is_some())
                {
                    let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return Ok(self.dynamic_get(node, obj, key));
                }
                if matches!(obj.ty(), Type::Bytes { .. }) {
                    return self.bytes_index(node, obj);
                }
                if let Some(value) = self.nullable_bytes_index(node, obj.clone())? {
                    return Ok(value);
                }
                if matches!(obj.ty(), Type::Union { .. }) {
                    let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    let value = self.dynamic_get(node, obj, key);
                    let result = self.ty(node)?;
                    return self.coerce(value, result, node);
                }
                if obj.ty() == Type::Dyn || matches!(obj.ty(), Type::Func { .. }) {
                    if matches!(obj.ty(), Type::Func { .. }) {
                        self.function_member_key(node, true)?;
                    }
                    let obj = self.coerce(obj, Type::Dyn, node)?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return Ok(self.dynamic_get(node, obj, key));
                }
                if matches!(obj.ty(), Type::Array { .. })
                    && parameter_abi::is_javascript(node)
                    && self.ty(node.argument_expression()).ok() == Some(Type::Symbol)
                {
                    // A symbol names an own property of the array, not an element.
                    let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return Ok(self.dynamic_get(node, obj, key));
                }
                if let Type::Array { elem } = obj.ty() {
                    // Comparisons must observe a missing slot as undefined,
                    // including through aliases of process.argv. Keep the
                    // owning array and defer extraction to dynamic lookup.
                    let parent = node.parent();
                    let equality = parent.kind() == SyntaxKind::BinaryExpression
                        && matches!(
                            parent.operator_token().kind(),
                            SyntaxKind::EqualsEqualsEqualsToken
                                | SyntaxKind::ExclamationEqualsEqualsToken
                                | SyntaxKind::EqualsEqualsToken
                                | SyntaxKind::ExclamationEqualsToken
                        );
                    let nullish_left = parent.kind() == SyntaxKind::BinaryExpression
                        && parent.operator_token().kind() == SyntaxKind::QuestionQuestionToken
                        && parent.left() == node;
                    let primitive = matches!(
                        *elem,
                        Type::String | Type::F64 | Type::Bool | Type::Bigint | Type::Symbol
                    );
                    let access_type = if node.parent().kind() == SyntaxKind::VariableDeclaration {
                        let symbol = self.symbol(node.parent().name());
                        self.bindings
                            .get(&symbol)
                            .or_else(|| self.module_bindings.get(&symbol))
                            .or_else(|| {
                                self.outer.iter().rev().find_map(|scope| scope.get(&symbol))
                            })
                            .map(|local| local.r#type.clone())
                            .or_else(|| self.var_types.get(&symbol).cloned())
                            .or_else(|| self.module_vars.get(&symbol).cloned())
                            .unwrap_or(self.ty(node)?)
                    } else {
                        self.ty(node)?
                    };
                    if self.reassigned.missing.contains(&node)
                        && *elem != Type::Dyn
                        && !self.optional_storage(&elem)
                    {
                        let index =
                            self.expected_expression(node.argument_expression(), Type::F64)?;
                        let value = Expr::ArrayGet {
                            arr: Box::new(obj),
                            index: Box::new(index),
                            r#type: *elem,
                            loc: self.loc(node),
                        };
                        return Ok(match self.raw_array_element(&value, node) {
                            Some(slot) => slot,
                            None => Expr::DynFrom {
                                value: Box::new(value),
                                r#type: Type::Dyn,
                                loc: self.loc(node),
                            },
                        });
                    }
                    let optional_result = self.optional_storage(&access_type);
                    let key = node.argument_expression();
                    let ordinary_index = key.kind() == SyntaxKind::NumericLiteral && {
                        let value = source_frontend::jsnum::from_string(key.text()).value();
                        value.is_finite()
                            && value >= 0.0
                            && value < f64::from(u32::MAX)
                            && value.fract() == 0.0
                    };
                    // Homogeneous tuples keep their array identity. Variable keys
                    // still follow ToPropertyKey and can address a missing slot.
                    if !ordinary_index && self.variable_tuple_slot(node) {
                        let source = primitives::primitive_source(key);
                        if matches!(self.ty(source)?, Type::Record { .. } | Type::Array { .. }) {
                            return Err(self.refuse(key, "tuple key requires object conversion"));
                        }
                        let key = self.dynamic_read_key_expression(key)?;
                        let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                        let value = self.dynamic_get(node, obj, key);
                        let result = if access_type == Type::Dyn || optional_result {
                            access_type
                        } else {
                            self.undefined_storage_type(*elem, node)?
                        };
                        return self.coerce(value, result, node);
                    }
                    if *elem == Type::Dyn
                        || self.optional_storage(&elem)
                        || self.process_member(node.expression(), "argv")
                        || (primitive && equality && ordinary_index)
                        || optional_result
                        || nullish_left
                    {
                        let key = self.property_key_expression(node.argument_expression())?;
                        let obj = self.coerce(obj, Type::Dyn, node.expression())?;
                        let value = self.dynamic_get(node, obj, key);
                        let result = if optional_result {
                            access_type
                        } else if *elem == Type::Dyn || self.optional_storage(&elem) {
                            *elem
                        } else {
                            self.undefined_storage_type(*elem, node)?
                        };
                        return self.coerce(value, result, node);
                    }
                    let index = self.expected_expression(node.argument_expression(), Type::F64)?;
                    return Ok(Expr::ArrayGet {
                        arr: Box::new(obj),
                        index: Box::new(index),
                        r#type: *elem,
                        loc: self.loc(node),
                    });
                }
                if let Type::Union { union_id } = obj.ty() {
                    let arms = self.unions[union_id].arms.clone();
                    let arrays = arms
                        .iter()
                        .filter_map(|arm| {
                            if let Type::Array { elem } = arm {
                                Some((**elem).clone())
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>();
                    if !arrays.is_empty()
                        && arms.iter().all(|arm| {
                            matches!(arm, Type::Array { .. } | Type::Null | Type::Undefined)
                        })
                    {
                        // A nullable dictionary payload still needs the source
                        // property read: an absent receiver throws, while a
                        // present array may return undefined for a missing key.
                        let index = self.expression(node.argument_expression())?;
                        if index.ty() != Type::F64 {
                            return Err(self.refuse(
                                node,
                                "nullable array indexing requires a represented numeric key",
                            ));
                        }
                        let key = Expr::ToString {
                            operand: Box::new(index),
                            r#type: Type::String,
                            loc: self.loc(node.argument_expression()),
                        };
                        let object = self.coerce(obj, Type::Dyn, node.expression())?;
                        let value = self.dynamic_get(node, object, key);
                        let element = if arrays.contains(&Type::Dyn) {
                            Type::Dyn
                        } else {
                            self.intern_union(arrays).ok_or_else(|| {
                                self.refuse(node, "array union element layout is recursive")
                            })?
                        };
                        let result = if element == Type::Dyn {
                            Type::Dyn
                        } else {
                            self.undefined_storage_type(element, node)?
                        };
                        return self.coerce(value, result, node);
                    }
                }
                if let Type::Record { shape_id } = obj.ty()
                    && self.records[shape_id].tuple
                {
                    return self.tuple_get(node, obj);
                }
                // A symbol key on an ordinary record (`plain[kByteLength]` in
                // ws's Sender) reads the shared property store; it never names
                // one of the record's string fields.
                if matches!(obj.ty(), Type::Record { shape_id }
                    if (parameter_abi::is_javascript(node) && self.records[shape_id].index_value.is_none())
                        || self.ty(node.argument_expression()).ok() == Some(Type::Symbol))
                {
                    let key = self.dynamic_read_key_expression(node.argument_expression())?;
                    return self.dictionary_get(node, obj, key);
                }
                let key = self.property_key_expression(node.argument_expression())?;
                self.dictionary_get(node, obj, key)
            }
            SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression => self.closure(node, None),
            SyntaxKind::ObjectLiteralExpression
                if parameter_abi::is_javascript(node)
                    && node.properties().into_iter().any(|property| {
                        property.kind() == SyntaxKind::PropertyAssignment
                            && self.data_property_name(property.name()).as_deref()
                                == Some("__proto__")
                            && primitives::primitive_source(property.initializer()).kind()
                                != SyntaxKind::NullKeyword
                    }) =>
            {
                // `{ __proto__: [] } instanceof Array` (TypeScript's emitted
                // `__extends`, evaluated only without Object.setPrototypeOf):
                // the property values are evaluated, then construction of an
                // object with that prototype throws JSR1031.
                let mut stmts = Vec::new();
                for property in node.properties() {
                    if property.kind() == SyntaxKind::PropertyAssignment {
                        let value = self.expression(property.initializer())?;
                        stmts.push(Stmt::Expression {
                            expr: value,
                            loc: self.loc(property),
                        });
                    }
                }
                let refusal = Expr::LibCall {
                    r#fn: "dyn.unportedConstruct".into(),
                    args: vec![Expr::DynFrom {
                        value: Box::new(Expr::StrLit {
                            value: "an object literal with a non-null __proto__".into(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    }],
                    r#type: Type::Dyn,
                    loc: loc.clone(),
                };
                Ok(Expr::Sequence {
                    stmts,
                    result: Box::new(refusal),
                    r#type: Type::Dyn,
                    loc,
                })
            }
            SyntaxKind::ObjectLiteralExpression => {
                let ty = self.ty(node)?;
                // `new Readable({ contentLength: ok ? Number(n) : null })` in
                // undici, where JSDoc declares `[opts.contentLength]` as a
                // number: JSDoc is not a runtime contract, so a JavaScript
                // literal that can store null in a field the contextual record
                // cannot hold is an ordinary dynamic object.
                if parameter_abi::is_javascript(node)
                    && let Type::Record { shape_id } = &ty
                    && node.properties().into_iter().any(|property| {
                        property.kind() == SyntaxKind::PropertyAssignment
                            && parameter_abi::may_be_null(property.initializer())
                            && self
                                .data_property_name(property.name())
                                .and_then(|name| {
                                    self.records[*shape_id]
                                        .fields
                                        .iter()
                                        .find(|field| field.name == name)
                                        .map(|field| field.r#type.clone())
                                })
                                .is_some_and(|field| match field {
                                    Type::Null | Type::Dyn => false,
                                    Type::Union { union_id } => {
                                        !self.unions[union_id].arms.contains(&Type::Null)
                                    }
                                    _ => true,
                                })
                    })
                {
                    return self.dynamic_accessor_literal(node);
                }
                self.record_literal(node, ty)
            }
            SyntaxKind::ConditionalExpression => {
                // JavaScript conditionals do not declare an ABI. The checker
                // can synthesize a structural common type that widens mutable
                // record fields (for example String -> Dyn), which cannot be
                // represented as an identity-preserving native record view.
                // Build the result from the actual branch ABIs instead.
                if parameter_abi::is_javascript(node) {
                    return self.inferred_conditional_expression(node);
                }
                let ty = self.ty(node)?;
                let ty = if matches!(ty, Type::F64 | Type::String | Type::Bool)
                    && self.argument_may_be_absent(node, &mut HashSet::new())
                {
                    // A branch can produce undefined despite the checked type.
                    // Leave conversion to the consuming JavaScript operation.
                    self.undefined_storage_type(ty, node)?
                } else {
                    ty
                };
                self.expected_expression(node, ty)
            }
            SyntaxKind::NullKeyword => Ok(Expr::UnitLit {
                unit: "null",
                r#type: Type::Null,
                loc,
            }),
            SyntaxKind::ArrayLiteralExpression => {
                let ty = self.ty(node)?;
                self.expected_expression(node, ty)
            }
            SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression => {
                let source = primitives::primitive_source(node);
                if source != node
                    && let Some(snapshot) = self.namespace_index_snapshot(source)?
                {
                    return Ok(snapshot);
                }
                // JSDoc casts to a structural object view do not change
                // the identity or the prototype of an array literal.
                if parameter_abi::is_javascript(node)
                    && node.expression().kind() == SyntaxKind::ArrayLiteralExpression
                    && let Ok(Type::Record { shape_id }) = self.ty(node)
                    && !self.records[shape_id].tuple
                {
                    return self.dynamic_literal(node.expression());
                }
                if self.optional_probe_assertion(node) {
                    return self.expression(node.expression());
                }
                let asserted = self.checker.get_type_at_location(node);
                if self.checker.ty(asserted).flags.intersects(TypeFlags::NEVER) {
                    // `value as never` is an erased TypeScript escape hatch,
                    // commonly used to query readonly literal tuples with a
                    // value that has already been checked at runtime. Never
                    // has no value ABI of its own; preserve the operand.
                    return self.expression(node.expression());
                }
                let target = self.ty(node)?;
                if let Some(record) = self.asserted_record_view(node, &target) {
                    // A property access can consume an assertion directly,
                    // without a contextual type for the containing record.
                    // Reuse the checked live view used by typed assignments.
                    let source = self.expected_expression(node.expression(), Type::Dyn)?;
                    let view = self.coerce(source, record, node)?;
                    return self.coerce(view, target, node);
                }
                if matches!(
                    node.expression().kind(),
                    SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression
                ) && self.ty(node.expression())? == Type::Dyn
                {
                    let erased = self.expression(node.expression())?;
                    // A fixed array argument reaches a rest function as one
                    // item. Erasing the function cannot turn that array into
                    // one of the scalar values its rest slot accepts.
                    if let Type::Func {
                        params: fixed,
                        rest: false,
                        ..
                    } = &target
                        && let Expr::DynFrom { value, .. } = &erased
                        && let Type::Func {
                            params, rest: true, ..
                        } = value.ty()
                        && let Some((Type::Array { elem }, prefix)) = params.split_last()
                        && matches!(
                            **elem,
                            Type::String | Type::F64 | Type::Bool | Type::Bigint | Type::Symbol
                        )
                        && matches!(fixed.get(prefix.len()), Some(Type::Array { .. }))
                    {
                        return Err(self.refuse(
                            node,
                            "a scalar rest parameter cannot receive a fixed array argument through a type assertion",
                        ));
                    }
                    return self.coerce(erased, target, node);
                }
                self.expected_expression(node.expression(), target)
            }
            SyntaxKind::ParenthesizedExpression
            | SyntaxKind::SatisfiesExpression
            | SyntaxKind::NonNullExpression => self.expression(node.expression()),
            SyntaxKind::PropertyAccessExpression if self.module_namespace(node.expression()) => {
                self.expression(node.name())
            }
            SyntaxKind::PropertyAccessExpression => {
                if parameter_abi::is_javascript(node)
                    && (node.name().text() == "__proto__"
                        && node.expression().kind() == SyntaxKind::ArrayLiteralExpression
                        || matches!(
                            node.name().text(),
                            "trim"
                                | "trimStart"
                                | "trimEnd"
                                | "toUpperCase"
                                | "toLowerCase"
                                | "charAt"
                                | "charCodeAt"
                                | "indexOf"
                                | "replace"
                                | "includes"
                                | "startsWith"
                                | "endsWith"
                                | "slice"
                                | "split"
                        ) && self.ty(node.expression()).ok() == Some(Type::String))
                {
                    let receiver = self.expression(node.expression())?;
                    let value = self.coerce(receiver, Type::Dyn, node.expression())?;
                    let key = Expr::StrLit {
                        value: node.name().text().into(),
                        r#type: Type::String,
                        loc: loc.clone(),
                    };
                    return Ok(self.dynamic_get(node, value, key));
                }
                // In strict functions, reading the implicit arguments.callee
                // throws at the access site, including inside a feature probe.
                if node.name().text() == "callee"
                    && node.expression().kind() == SyntaxKind::Identifier
                    && node.expression().text() == "arguments"
                    && receivers::strict(node)
                {
                    let symbol = self.symbol(node.expression());
                    if symbol == 0
                        || self
                            .checker
                            .sym(source_frontend::prelude::SymbolId(symbol))
                            .value_declaration
                            .is_nil()
                    {
                        self.ensure_exception_classes(node)?;
                        let message = "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them";
                        let mut helper =
                            helpers::Helper::new("strict_callee", vec![], Type::Dyn, loc.clone());
                        helper
                            .function
                            .body
                            .push(numeric_binary::numeric_type_error(message, loc.clone()));
                        return Ok(Expr::Call {
                            callee: self.install_helper(helper.function),
                            args: vec![],
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                if node.name().text() == "prototype"
                    && node.expression().kind() == SyntaxKind::Identifier
                    && parameter_abi::is_javascript(node)
                    && node.expression().text() == "String"
                    && {
                        let symbol = self.symbol(node.expression());
                        self.primitive_symbol(symbol, "String", None)
                    }
                {
                    let constructor = self.expression(node.expression())?;
                    let owner = self.coerce(constructor, Type::Dyn, node.expression())?;
                    return Ok(self.dynamic_get(
                        node,
                        owner,
                        Expr::StrLit {
                            value: "prototype".into(),
                            r#type: Type::String,
                            loc: self.loc(node),
                        },
                    ));
                }
                if node.expression().kind() == SyntaxKind::Identifier
                    && self.standard_object(node.expression())
                    && matches!(
                        node.name().text(),
                        "keys"
                            | "values"
                            | "entries"
                            | "assign"
                            | "create"
                            | "freeze"
                            | "isFrozen"
                            | "seal"
                            | "isSealed"
                            | "preventExtensions"
                            | "isExtensible"
                            | "getPrototypeOf"
                            | "setPrototypeOf"
                            | "defineProperty"
                            | "defineProperties"
                            | "getOwnPropertyDescriptor"
                            | "getOwnPropertyDescriptors"
                            | "getOwnPropertyNames"
                            | "getOwnPropertySymbols"
                            | "fromEntries"
                            | "is"
                            | "hasOwn"
                            | "groupBy"
                    )
                    && !(node.parent().kind() == SyntaxKind::CallExpression
                        && node.parent().expression() == node)
                {
                    // A standard function read as a value is the same function
                    // the constructor value exposes (`context.Object.keys`).
                    if !matches!(
                        node.name().text(),
                        "seal" | "isSealed" | "preventExtensions" | "isExtensible" | "groupBy"
                    ) {
                        let owner = Expr::Intrinsic {
                            name: "global.objectConstructor".into(),
                            args: vec![],
                            r#type: Type::Dyn,
                            loc: loc.clone(),
                        };
                        let key = Expr::StrLit {
                            value: node.name().text().to_string(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        };
                        return Ok(self.dynamic_get(node, owner, key));
                    }
                    // Feature tests of the rest observe a function; calling
                    // through the value is refused.
                    let name = format!("Object.{}", node.name().text());
                    let closure = self.unported_function_value(
                        &format!("native_object_{}_unported_value", node.name().text()),
                        &name,
                        node,
                    );
                    return self.coerce(closure, Type::Dyn, node);
                }
                if node.name().text() == "prototype"
                    && node.expression().kind() == SyntaxKind::Identifier
                    && node.expression().text() == "Function"
                    && self.standard_constructor_typeof(node.expression())
                {
                    let owner = self.expression(node.expression())?;
                    let owner = self.coerce(owner, Type::Dyn, node.expression())?;
                    return Ok(Expr::LibCall {
                        r#fn: "function.prototype".into(),
                        args: vec![owner],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.name().text() == "prototype"
                    && let Some(function) = self.ordinary_function_reference(node.expression())
                {
                    // `Reader.prototype` of a `function` constructor: every
                    // ordinary function owns a lazily created prototype object
                    // (the same one `new Reader()` links instances to).
                    let value = self.expression(function)?;
                    let value = self.coerce(value, Type::Dyn, function)?;
                    return Ok(Expr::LibCall {
                        r#fn: "function.prototype".into(),
                        args: vec![value],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.name().text() == "Buffer" && self.standard_buffer_value(node) {
                    return Ok(Expr::Intrinsic {
                        name: "global.bufferConstructor".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if let Some(value) = self.fs_flag_constant(node, false)? {
                    return Ok(value);
                }

                if let Some(value) = self.immediate_set_first(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.immediate_map_first(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.module_metadata(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.console_value(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.enum_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.codec_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.string_decoder_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.symbol_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.regex_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.statfs_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.stats_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.dirent_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.bun_file_property(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.path_namespace_property(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.error_capture_stack_trace_value(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.class_prototype_data_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.class_prototype_value(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.class_get(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.array_method_value(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.primitive_get(node)? {
                    return Ok(value);
                }
                self.record_get(node)
            }
            SyntaxKind::BigIntLiteral => Ok(self.bigint_literal(node)),
            SyntaxKind::NumericLiteral => Ok(numeric_binary::literal(node, loc)),
            SyntaxKind::TemplateExpression => self.template_expression(node),
            SyntaxKind::TaggedTemplateExpression => {
                if let Some(value) = self.string_raw_template(node)? {
                    Ok(value)
                } else {
                    self.tagged_template_expression(node)
                }
            }
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => {
                self.cooked_string(node)
            }
            SyntaxKind::TrueKeyword | SyntaxKind::FalseKeyword => Ok(Expr::BoolLit {
                value: node.kind() == SyntaxKind::TrueKeyword,
                r#type: Type::Bool,
                loc,
            }),
            SyntaxKind::Identifier => {
                let trace_identifier =
                    std::env::var_os("JS_RUST_TRACE_IDENTIFIER_STAGES").is_some();
                let symbol = self.symbol(node);
                if trace_identifier {
                    eprintln!(
                        "js-rust: identifier stage symbol {}:{}..{} {}",
                        self.file,
                        node.pos(),
                        node.end(),
                        node.text()
                    );
                }
                let ambient_global = self.ambient_reference(symbol);
                if ambient_global && let Some(value) = self.global_console_value(node)? {
                    return Ok(value);
                }
                if matches!(node.text(), "globalThis" | "global") && ambient_global {
                    // The global object exposes the Error constructors and
                    // constructs DataViews.
                    self.ensure_exception_classes(node)?;
                    self.data_view_record();
                    return Ok(Expr::Intrinsic {
                        name: "global.object".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if matches!(node.text(), "self" | "window")
                    && ambient_global
                    && self.unavailable_ambient_typeof(node)
                {
                    // Node has no `self`/`window` global: `typeof self` is
                    // "undefined" and reading the name throws ReferenceError.
                    self.ensure_exception_classes(node)?;
                    let name = node.text().to_string();
                    let mut helper = helpers::Helper::new(
                        &format!("unavailable_global_{name}"),
                        vec![],
                        Type::Dyn,
                        loc.clone(),
                    );
                    helper.function.body.push(Stmt::Throw {
                        value: Expr::LibCall {
                            r#fn: "error.new".into(),
                            args: vec![Expr::StrLit {
                                value: format!("{name} is not defined"),
                                r#type: Type::String,
                                loc: loc.clone(),
                            }],
                            r#type: Type::Object {
                                class_name: "%ReferenceError".into(),
                            },
                            loc: loc.clone(),
                        },
                        loc: loc.clone(),
                    });
                    return Ok(Expr::Call {
                        callee: self.install_helper(helper.function),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "navigator" && ambient_global {
                    return Ok(Expr::Intrinsic {
                        name: "global.navigator".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "process" && ambient_global {
                    // The process object is an event emitter and creates
                    // errors for its warnings.
                    self.ensure_exception_classes(node)?;
                    self.event_emitter_class(node);
                    return Ok(Expr::Intrinsic {
                        name: "global.process".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "fetch" && ambient_global {
                    return Ok(Expr::Intrinsic {
                        name: "global.fetch".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "Buffer" && ambient_global && self.standard_buffer_value(node) {
                    return Ok(Expr::Intrinsic {
                        name: "global.bufferConstructor".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "crypto"
                    && ambient_global
                    && (symbol == 0 || self.standard_web_function(node))
                {
                    return Ok(Expr::Intrinsic {
                        name: "global.webcrypto".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if self.standard_performance_value(node)
                    || (node.text() == "performance" && ambient_global)
                {
                    return Ok(Expr::Intrinsic {
                        name: "global.performance".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "AbortController" && ambient_global {
                    self.ensure_exception_classes(node)?;
                    return Ok(Expr::Intrinsic {
                        name: "global.abortController".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "AbortSignal" && ambient_global {
                    self.ensure_exception_classes(node)?;
                    return Ok(Expr::Intrinsic {
                        name: "global.abortSignal".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if ambient_global
                    && let Some(name) = match node.text() {
                        "ReadableStream" => Some("global.readableStreamConstructor"),
                        "TransformStream" => Some("global.transformStreamConstructor"),
                        "Blob" => Some("global.blobConstructor"),
                        "URLSearchParams" => Some("global.urlSearchParamsConstructor"),
                        "File" => Some("global.fileConstructor"),
                        "URL" => Some("global.urlConstructor"),
                        "MessagePort" => Some("global.messagePortConstructor"),
                        "Response" => Some("global.responseConstructor"),
                        "Request" => Some("global.requestConstructor"),
                        "Headers" => Some("global.headersConstructor"),
                        "FormData" => Some("global.formDataConstructor"),
                        "Uint8Array" => Some("global.uint8ArrayConstructor"),
                        // `util.Array !== Array` (protobufjs's writer).
                        "Array" => Some("global.arrayConstructor"),
                        "Math" if self.primitive_symbol(symbol, "Math", None) => {
                            Some("global.math")
                        }
                        "JSON" if self.primitive_symbol(symbol, "JSON", None) => {
                            Some("global.json")
                        }
                        "eval" if self.primitive_symbol(symbol, "eval", None) => {
                            Some("global.eval")
                        }
                        "BigInt" if self.standard_bigint_value(node) => {
                            Some("global.bigintConstructor")
                        }
                        "ArrayBuffer" => Some("global.arrayBufferConstructor"),
                        "DataView" => {
                            self.data_view_record();
                            Some("global.dataViewConstructor")
                        }
                        "structuredClone" => Some("global.structuredClone"),
                        "Iterator" => Some("global.iteratorConstructor"),
                        "setImmediate" => Some("global.setImmediate"),
                        "queueMicrotask" => Some("global.queueMicrotask"),
                        "setTimeout" => Some("global.setTimeout"),
                        "setInterval" => Some("global.setInterval"),
                        "clearTimeout" => Some("global.clearTimeout"),
                        "clearInterval" => Some("global.clearInterval"),
                        "clearImmediate" => Some("global.clearImmediate"),
                        "Float16Array" => Some("global.float16ArrayConstructor"),
                        "Float32Array" => Some("global.float32ArrayConstructor"),
                        "Float64Array" => Some("global.float64ArrayConstructor"),
                        "Int8Array" => Some("global.int8ArrayConstructor"),
                        "Int16Array" => Some("global.int16ArrayConstructor"),
                        "Int32Array" => Some("global.int32ArrayConstructor"),
                        "Uint8ClampedArray" => Some("global.uint8ClampedArrayConstructor"),
                        "Uint16Array" => Some("global.uint16ArrayConstructor"),
                        "Uint32Array" => Some("global.uint32ArrayConstructor"),
                        "BigInt64Array" => Some("global.bigInt64ArrayConstructor"),
                        "BigUint64Array" => Some("global.bigUint64ArrayConstructor"),
                        "WeakMap" => Some("global.weakMapConstructor"),
                        "WeakSet" => Some("global.weakSetConstructor"),
                        "WeakRef" => Some("global.weakRefConstructor"),
                        "FinalizationRegistry" => Some("global.finalizationRegistryConstructor"),
                        "Proxy" => Some("global.proxyConstructor"),
                        "Symbol" if self.standard_symbol(node) => Some("global.symbolConstructor"),
                        "Reflect" => Some("global.reflect"),
                        "Object" if self.standard_object(node) => Some("global.objectConstructor"),
                        _ => None,
                    }
                {
                    if name == "global.reflect" {
                        self.class_list_constructor(node)?;
                    }
                    return Ok(Expr::Intrinsic {
                        name: name.into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                let native = self.native_symbol(node);
                if self
                    .native_functions
                    .get(&native)
                    .is_some_and(|(module, member)| *module == "url" && member == "URL")
                {
                    return Ok(Expr::Intrinsic {
                        name: "global.urlConstructor".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                // WHATWG compression streams (Recker's compression plugin
                // feature-tests `typeof CompressionStream`): the globals are
                // functions whose construction throws JSR1031 natively.
                // `key instanceof CryptoKey` (jose's isCryptoKey): CryptoKey's
                // constructor is illegal in Node too; no native value carries
                // its prototype, so the check is false.
                if ambient_global
                    && matches!(
                        node.text(),
                        "CompressionStream" | "DecompressionStream" | "CryptoKey"
                    )
                {
                    let name = node.text().to_string();
                    return Ok(self.unported_function_value(
                        &format!("native_global_{name}_unported"),
                        &name,
                        node,
                    ));
                }
                if node.text() == "Intl" && ambient_global {
                    return Ok(Expr::Intrinsic {
                        name: "global.intl".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if ambient_global && let Some(value) = self.commonjs_path_global(node) {
                    return Ok(Expr::StrLit {
                        value,
                        r#type: Type::String,
                        loc,
                    });
                }
                if let Some(module) = self.native_namespace_binding(node) {
                    return self.native_module_namespace_value(node, module);
                }
                if ambient_global && self.webassembly_global(node) {
                    // Instantiation failures surface as Error objects.
                    self.ensure_exception_classes(node)?;
                    return Ok(Expr::Intrinsic {
                        name: "global.webAssembly".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if ambient_global && self.unavailable_ambient_typeof(node) {
                    // `typeof` observes an unavailable host global as
                    // "undefined", while an ordinary read still throws the
                    // catchable ReferenceError required by JavaScript. This
                    // lets feature-gated dependency code remain in the graph
                    // without pretending the host API exists.
                    return Ok(Expr::Intrinsic {
                        name: "global.unbound".into(),
                        args: vec![Expr::StrLit {
                            value: node.text().to_string(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if ambient_global && node.text().starts_with("__") && node.text().ends_with("__") {
                    // Bundlers commonly replace stamp identifiers before this
                    // stage. In an unbundled checkout they are ordinary
                    // unresolvable references, and JavaScript throws a
                    // catchable ReferenceError when the callback reads them.
                    return Ok(Expr::Intrinsic {
                        name: "global.unbound".into(),
                        args: vec![Expr::StrLit {
                            value: node.text().to_string(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if let Some(value) = self.global_numeric_value(node, symbol) {
                    return Ok(value);
                }
                if node.text() == "RegExp" && self.regex_symbol(symbol) {
                    return Ok(Expr::LibCall {
                        r#fn: "regex.globalValue".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "Map" && self.primitive_symbol(symbol, "Map", None) {
                    return Ok(Expr::LibCall {
                        r#fn: "map.constructorValue".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                // `instanceOf: Date` (js-yaml's timestamp type): the constructor
                // as a value, observed by `instanceof` and `typeof`.
                if node.text() == "Date" && self.primitive_symbol(symbol, "Date", None) {
                    return Ok(Expr::LibCall {
                        r#fn: "date.constructorValue".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                // `super.toJSON(_, ctx, Set)` (yaml's YAMLSet): the constructor
                // passed as a value and constructed with `new Type()`.
                if node.text() == "Set" && self.primitive_symbol(symbol, "Set", None) {
                    return Ok(Expr::LibCall {
                        r#fn: "set.constructorValue".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if node.text() == "Promise"
                    && symbol != 0
                    && self
                        .checker
                        .sym(source_frontend::prelude::SymbolId(symbol))
                        .name
                        .as_ref()
                        == "Promise"
                    && self.standard_promise(source_frontend::prelude::SymbolId(symbol))
                {
                    return Ok(Expr::LibCall {
                        r#fn: "promise.constructorValue".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if trace_identifier {
                    eprintln!(
                        "js-rust: identifier stage class-value {}:{}..{}",
                        self.file,
                        node.pos(),
                        node.end()
                    );
                }
                if let Some(value) = self.class_value(node)? {
                    return Ok(value);
                }
                if trace_identifier {
                    eprintln!(
                        "js-rust: identifier stage function-value {}:{}..{}",
                        self.file,
                        node.pos(),
                        node.end()
                    );
                }
                if self.functions.contains(symbol)
                    && let Some(cell) = self.module_bindings.get(&symbol)
                    && cell.mutable
                    && cell.r#type == Type::Dyn
                {
                    return Ok(Expr::VarRef {
                        local_id: cell.id.clone(),
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if let Some(signature) =
                    self.request_function(symbol, node, functions::UseKind::Value)?
                {
                    return Ok(Expr::Closure {
                        fn_name: signature.name.clone(),
                        captures: vec![],
                        r#type: Type::Func {
                            rest: signature.rest,
                            params: signature.params.iter().map(|p| p.r#type.clone()).collect(),
                            ret: Box::new(signature.return_type.clone()),
                        },
                        loc,
                    });
                }
                if node.text() == "undefined"
                    && symbol != 0
                    && !self.bindings.contains_key(&symbol)
                    && self
                        .checker
                        .sym(source_frontend::prelude::SymbolId(symbol))
                        .value_declaration
                        .is_nil()
                {
                    return Ok(Expr::UnitLit {
                        unit: "undefined",
                        r#type: Type::Undefined,
                        loc,
                    });
                }
                if trace_identifier {
                    eprintln!(
                        "js-rust: identifier stage binding {}:{}..{}",
                        self.file,
                        node.pos(),
                        node.end()
                    );
                }
                let local = self.binding(node)?;
                let value = Expr::VarRef {
                    local_id: local.id,
                    r#type: local.r#type,
                    loc,
                };
                if value.ty() == Type::Dyn && self.native_dynamic_values.contains(&symbol) {
                    return Ok(value);
                }
                if value.ty() == Type::Dyn && self.bind_intrinsic_value(node, &mut HashSet::new()) {
                    return Ok(value);
                }
                if value.ty() == Type::Dyn
                    && let Some(signature) = self.recursive_functions.get(&symbol).cloned()
                    && signature != Type::Dyn
                {
                    return Ok(Expr::DynCheck {
                        value: Box::new(value),
                        r#type: signature,
                        loc: self.loc(node),
                    });
                }
                if self.var_types.contains_key(&symbol) {
                    if trace_identifier {
                        eprintln!(
                            "js-rust: identifier stage variable-narrowing {}:{}..{}",
                            self.file,
                            node.pos(),
                            node.end()
                        );
                    }
                    if !self.var_defined.contains(&symbol) {
                        if let Some(present) = self.nonoptional_property_guarded_value(node, &value)
                        {
                            return Ok(present);
                        }
                        if let Some(array) = self.array_guarded_value(node, &value) {
                            return Ok(array);
                        }
                        if let Some(record) = self.validated_record_value(node, &value) {
                            return Ok(record);
                        }
                        if matches!(value.ty(), Type::Union { .. })
                            && self
                                .ty(node)
                                .is_ok_and(|ty| matches!(ty, Type::Record { .. }))
                        {
                            return self.narrowed(value, node);
                        }
                        return Ok(value);
                    }
                    // JavaScript implementation inference can be `any` even
                    // when its public ABI owns an optional typed slot. A live
                    // presence fact proves the single non-undefined arm, but
                    // not a particular arm of a wider or nullable union.
                    if let Type::Union { union_id } = value.ty()
                        && self.checker_any(node)
                    {
                        let arms = &self.unions[union_id].arms;
                        if arms.len() == 2
                            && arms.contains(&Type::Undefined)
                            && let Some((tag, target)) = arms.iter().enumerate().find(|(_, arm)| {
                                !matches!(arm, Type::Undefined | Type::Null | Type::Void)
                            })
                        {
                            return Ok(Expr::UnionNarrow {
                                union_id: format!("u{union_id}"),
                                tag,
                                value: Box::new(value),
                                r#type: target.clone(),
                                loc: self.loc(node),
                            });
                        }
                    }
                }
                if trace_identifier {
                    eprintln!(
                        "js-rust: identifier stage general-narrowing {}:{}..{}",
                        self.file,
                        node.pos(),
                        node.end()
                    );
                }
                self.narrowed(value, node)
            }
            SyntaxKind::PostfixUnaryExpression => self.update_expression(node),
            SyntaxKind::PrefixUnaryExpression
                if matches!(
                    node.operator(),
                    SyntaxKind::PlusPlusToken | SyntaxKind::MinusMinusToken
                ) =>
            {
                self.update_expression(node)
            }
            SyntaxKind::PrefixUnaryExpression => {
                let op = match node.operator() {
                    SyntaxKind::PlusToken => "+",
                    SyntaxKind::MinusToken => "-",
                    SyntaxKind::ExclamationToken => "!",
                    SyntaxKind::TildeToken => "~",
                    _ => return Err(self.refuse(node, "unary operator is not ported")),
                };
                if op == "!" {
                    let raw = self.condition_value(node.operand())?;
                    let operand = self.condition(raw, node.operand())?;
                    return Ok(Expr::Unary {
                        op: "!".into(),
                        operand: Box::new(operand),
                        r#type: Type::Bool,
                        loc,
                    });
                }
                let raw = self.expression(node.operand())?;
                if op == "+" {
                    return self.primitive_number(raw, node);
                }
                if op == "~" {
                    return self.numeric_not(raw, node);
                }
                if op == "-" && raw.ty() == Type::Bigint {
                    return Ok(self.bigint_operation("bigint.neg", vec![raw], node));
                }
                let raw = if op == "-"
                    && raw.ty() != Type::F64
                    && self.ty(node).is_ok_and(|ty| ty == Type::F64)
                {
                    self.primitive_number(raw, node)?
                } else {
                    raw
                };
                let operand = Box::new(raw);
                if !matches!((op, operand.ty()), ("-", Type::F64) | ("!", Type::Bool)) {
                    return Err(self.refuse(node, "unary coercions are not ported"));
                }
                let r#type = if op == "!" { Type::Bool } else { Type::F64 };
                Ok(Expr::Unary {
                    op: op.into(),
                    operand,
                    r#type,
                    loc,
                })
            }
            SyntaxKind::BinaryExpression => {
                if node.operator_token().kind() == SyntaxKind::CommaToken {
                    let left = self.expression(node.left())?;
                    let right = self.expression(node.right())?;
                    let r#type = right.ty();
                    return Ok(Expr::Sequence {
                        stmts: vec![Stmt::Expression {
                            expr: left,
                            loc: self.loc(node.left()),
                        }],
                        result: Box::new(right),
                        r#type,
                        loc,
                    });
                }
                if node.operator_token().kind() == SyntaxKind::QuestionQuestionToken
                    && node.right().kind() == SyntaxKind::NumericLiteral
                    && source_frontend::jsnum::from_string(node.right().text()).value() == 0.0
                    && let Some(value) = self.fs_flag_constant(node.left(), true)?
                {
                    return Ok(value);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && let Some(value) = self.bytes_assignment(node, None)?
                {
                    return Ok(value);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && primitives::primitive_source(node.left()).kind()
                        == SyntaxKind::ObjectLiteralExpression
                {
                    return self.object_assignment_expression(node);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && primitives::primitive_source(node.left()).kind()
                        == SyntaxKind::ArrayLiteralExpression
                {
                    return self.array_assignment_expression(node);
                }
                if node.operator_token().kind() == SyntaxKind::QuestionQuestionEqualsToken {
                    return self.nullish_assignment_expression(node);
                }
                if matches!(
                    node.operator_token().kind(),
                    SyntaxKind::BarBarEqualsToken | SyntaxKind::AmpersandAmpersandEqualsToken
                ) {
                    return self.logical_assignment_expression(node);
                }
                if let Some(op) = updates::compound_operator(node.operator_token().kind()) {
                    return self.compound_assignment(node, op);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && node.left().kind() == SyntaxKind::PropertyAccessExpression
                    && node.left().name().kind() == SyntaxKind::PrivateIdentifier
                {
                    return self.private_assignment(node);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && let Some(value) = self.class_prototype_data_assignment(node)?
                {
                    return Ok(value);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && node.left().kind() == SyntaxKind::PropertyAccessExpression
                    && let Some(value) = self.class_accessor_assignment(node)?
                {
                    return Ok(value);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && primitives::primitive_source(node.left()).kind()
                        == SyntaxKind::PropertyAccessExpression
                {
                    return self.property_assignment_expression(node);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && primitives::primitive_source(node.left()).kind() == SyntaxKind::Identifier
                {
                    return self.local_assignment_expression(node);
                }
                if node.operator_token().kind() == SyntaxKind::EqualsToken
                    && primitives::primitive_source(node.left()).kind()
                        == SyntaxKind::ElementAccessExpression
                {
                    return self.dynamic_element_assignment_expression(node);
                }
                if node.operator_token().kind() == SyntaxKind::InstanceOfKeyword {
                    return self.class_instanceof(node);
                }
                if node.operator_token().kind() == SyntaxKind::InKeyword
                    && node.left().kind() == SyntaxKind::PrivateIdentifier
                {
                    return self.private_brand_check(node);
                }
                let op = match node.operator_token().kind() {
                    SyntaxKind::LessThanToken => "<",
                    SyntaxKind::LessThanEqualsToken => "<=",
                    SyntaxKind::GreaterThanToken => ">",
                    SyntaxKind::GreaterThanEqualsToken => ">=",
                    SyntaxKind::EqualsEqualsEqualsToken => "===",
                    SyntaxKind::ExclamationEqualsEqualsToken => "!==",
                    SyntaxKind::EqualsEqualsToken => "==",
                    SyntaxKind::ExclamationEqualsToken => "!=",
                    SyntaxKind::AmpersandAmpersandToken => "&&",
                    SyntaxKind::BarBarToken => "||",
                    SyntaxKind::QuestionQuestionToken => "??",
                    SyntaxKind::InKeyword => "in",
                    kind => numeric_binary::numeric_operator(kind)
                        .ok_or_else(|| self.refuse(node, "binary operator is not ported"))?,
                };
                self.binary(node, op)
            }
            SyntaxKind::VoidExpression => {
                let mut value = self.expression(node.expression())?;
                if matches!(value.ty(), Type::Null | Type::Undefined) {
                    value = self.coerce(value, Type::Dyn, node.expression())?;
                }
                Ok(Expr::Sequence {
                    stmts: vec![Stmt::Expression {
                        expr: value,
                        loc: loc.clone(),
                    }],
                    result: Box::new(Expr::DynFrom {
                        value: Box::new(Expr::UnitLit {
                            unit: "undefined",
                            r#type: Type::Undefined,
                            loc: loc.clone(),
                        }),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    }),
                    r#type: Type::Dyn,
                    loc,
                })
            }
            SyntaxKind::TypeOfExpression => {
                if self.commonjs_path_global(node.expression()).is_some() {
                    return Ok(Expr::StrLit {
                        value: "string".into(),
                        r#type: Type::String,
                        loc,
                    });
                }
                if self.standard_performance_value(node.expression()) {
                    return Ok(Expr::StrLit {
                        value: "object".into(),
                        r#type: Type::String,
                        loc,
                    });
                }
                if !self.commonjs_require_reference(node.expression())
                    && self.unavailable_ambient_typeof(node.expression())
                {
                    return Ok(Expr::StrLit {
                        value: "undefined".into(),
                        r#type: Type::String,
                        loc,
                    });
                }
                if self
                    .native_namespace(node.expression())
                    .is_some_and(|module| matches!(module, "Bun" | "process"))
                {
                    // Ambient host namespaces do not own a runtime cell in
                    // the generated program. Their Rust adapters are present
                    // by construction, so a host-availability guard observes
                    // the same object-like namespace without trying to capture
                    // an unlowered declaration-file symbol.
                    return Ok(Expr::StrLit {
                        value: "object".into(),
                        r#type: Type::String,
                        loc,
                    });
                }
                if self.commonjs_require_reference(node.expression()) {
                    // A CommonJS module's `require` is always a function.
                    return Ok(Expr::StrLit {
                        value: "function".into(),
                        r#type: Type::String,
                        loc,
                    });
                }
                if self.standard_buffer_value(node.expression())
                    || self.standard_bigint_value(node.expression())
                    || self.standard_constructor_typeof(node.expression())
                    || self.native_callable_value(node.expression())
                {
                    return Ok(Expr::StrLit {
                        value: "function".into(),
                        r#type: Type::String,
                        loc,
                    });
                }
                if let Some(value) = self.class_method_typeof(node)? {
                    return Ok(value);
                }
                let value = self.condition_value(node.expression())?;
                if async_context::instance(&value.ty())
                    || weak_maps::instance(&value.ty())
                    || classes::weak_sets::instance(&value.ty())
                {
                    return Ok(Expr::Sequence {
                        stmts: vec![Stmt::Expression {
                            expr: value,
                            loc: loc.clone(),
                        }],
                        result: Box::new(Expr::StrLit {
                            value: "object".into(),
                            r#type: Type::String,
                            loc: loc.clone(),
                        }),
                        r#type: Type::String,
                        loc,
                    });
                }
                let value = self.coerce(value, Type::Dyn, node)?;
                Ok(Expr::LibCall {
                    r#fn: "dyn.typeof".into(),
                    args: vec![value],
                    r#type: Type::String,
                    loc,
                })
            }
            SyntaxKind::CallExpression
                if node.arguments().is_empty() && {
                    // UMD global detection: `Function('return this')()`.
                    // A sloppy function called without a receiver returns the
                    // global object; no source text is evaluated.
                    let factory = primitives::primitive_source(node.expression());
                    factory.kind() == SyntaxKind::CallExpression
                        && factory.expression().kind() == SyntaxKind::Identifier
                        && factory.expression().text() == "Function"
                        && {
                            let args = factory.arguments().into_iter().collect::<Vec<_>>();
                            matches!(args.as_slice(), [body]
                                if body.kind() == SyntaxKind::StringLiteral
                                    && body.text().trim() == "return this")
                        }
                        && {
                            let symbol = self.symbol(factory.expression());
                            self.ambient_reference(symbol)
                        }
                } =>
            {
                self.ensure_exception_classes(node)?;
                self.data_view_record();
                Ok(Expr::Intrinsic {
                    name: "global.object".into(),
                    args: vec![],
                    r#type: Type::Dyn,
                    loc,
                })
            }
            SyntaxKind::CallExpression => {
                // `Readable.fromWeb(response.body)` (Recker's GeoIP loader): the
                // Node stream state machine is not ported natively, so the
                // web-stream adapters throw JSR1031 when they run.
                let callee = node.expression();
                if callee.kind() == SyntaxKind::PropertyAccessExpression
                    && matches!(callee.name().text(), "fromWeb" | "toWeb")
                    && callee.expression().kind() == SyntaxKind::Identifier
                {
                    let symbol = self.native_symbol(callee.expression());
                    if let Some((module, class)) = self.native_functions.get(&symbol).cloned()
                        && matches!(module, "stream" | "node:stream")
                        && matches!(class.as_str(), "Readable" | "Writable" | "Duplex")
                    {
                        let label = format!("stream.{class}.{}", callee.name().text());
                        return self.unported_call_when_run(node, &label);
                    }
                }
                if let Some(value) = self.stream_static_call(node)? {
                    return Ok(value);
                }
                if let Err(error) = self.validate_tls_peer_certificate_call(node) {
                    // A peer certificate used beyond the represented fields
                    // (Recker's TLS inspector reads `subjectaltname`, `pubkey`,
                    // `ext_key_usage`, raw issuer/subject objects): the call
                    // throws JSR1031 when it runs instead of reading undefined.
                    if self.tls_peer_certificate_call(node) {
                        return self.unported_call_when_run(
                            node,
                            "TLS peer certificate use beyond valid_from, valid_to, fingerprints, serialNumber, ca and name attributes",
                        );
                    }
                    return Err(error);
                }
                self.demand_event_emitter_extension_method(node)?;
                if let Some(value) = self.bun_ffi_call(node)? {
                    return Ok(value);
                }
                if self.null_object_factory_call(node) {
                    return Ok(Expr::Intrinsic {
                        name: "object.nullConstructor".into(),
                        args: vec![],
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                if let Some(value) = self.spawn_sync_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.timer_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.child_event_call(node)? {
                    return Ok(value);
                }
                // A `Bun.spawn` child's stdin is a FileSink (`proc.stdin.write(text)`
                // in red-dev's bounded commands); try it before Node's stream ABI.
                if let Some(value) = self.bun_child_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.child_stdin_call(node, false)? {
                    return Ok(value);
                }
                if let Some(value) = self.bun_shell_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.bun_file_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_hash_chain(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_sign_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_sign_handle_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_hash_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_hash_handle_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_private_key_export_chain(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.crypto_web_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.sqlite_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.inspector_session_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.dynamic_import_call(node, None)? {
                    return Ok(value);
                }
                if let Some(value) = self.immediate_map_next(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.stored_map_next(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.generator_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.bun_response_text(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.function_source_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.boxed_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.process_stdin_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.process_write(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.process_exception_listener(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.buffer_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.typed_array_static_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.stats_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.dirent_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_get_prototype_of_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_is_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_is_frozen_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.standard_object_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_freeze_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.map_subclass_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.byte_subclass_call(node)? {
                    return Ok(value);
                }
                // `process.hrtime.bigint()` (pino's lib/time.js).
                if node.arguments().is_empty()
                    && node.expression().kind() == SyntaxKind::PropertyAccessExpression
                    && node.expression().question_dot_token().is_nil()
                    && node.expression().name().text() == "bigint"
                    && node.expression().expression().kind() == SyntaxKind::PropertyAccessExpression
                    && node.expression().expression().name().text() == "hrtime"
                    && self.native_namespace(node.expression().expression().expression())
                        == Some("process")
                {
                    return Ok(Expr::LibCall {
                        r#fn: "process.hrtimeBigint".into(),
                        args: vec![],
                        r#type: Type::Bigint,
                        loc: self.loc(node),
                    });
                }
                if let Some(value) = self.event_emitter_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.dom_event_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.dom_target_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.standard_function_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.number_predicate_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.number_parser_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.bigint_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.regex_new(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.codec_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.primitive_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_prototype_has_own_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.function_receiver_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.json_function_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.promisify_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.weak_map_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.async_resource_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.weak_set_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.async_context_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_get_own_property_descriptor(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_get_own_property_names(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_get_own_property_descriptors(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_get_own_property_symbols(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_define_properties(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_define_data(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.reflect_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.object_reflection(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.console_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.string_decoder_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.symbol_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.array_buffer_is_view(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.node_assert_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.promise_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.error_capture_stack_trace_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.function_bind(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.callable_assign(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.regex_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.path_namespace_call(node)? {
                    return Ok(value);
                }
                let native_member = node.expression();
                if native_member.kind() == SyntaxKind::PropertyAccessExpression
                    && let Some(module) = self.native_namespace(native_member.expression())
                {
                    return self.native_call(node, module, native_member.name().text());
                }
                if let Some(value) = self.namespace_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.class_symbol_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.class_static_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.class_call(node)? {
                    return Ok(value);
                }
                if let Some(value) = self.error_call(node)? {
                    return Ok(value);
                }
                let member = node.expression();
                if self.commonjs_import(member).is_some() {
                    return self.call_value(node);
                }
                if member.kind() == SyntaxKind::PropertyAccessExpression {
                    // A heterogeneous literal receiver may have no closed
                    // checker layout even though concat itself establishes an
                    // owning Array<Dyn> contract. Dispatch from that contract
                    // before probing the receiver as a standalone expression.
                    if member.name().text() == "concat"
                        && self.array_concat_result_type(node).is_some()
                    {
                        return self.array_call(node);
                    }
                    let symbol = self.symbol(member.expression());
                    let mut receiver_type = self
                        .bindings
                        .get(&symbol)
                        .or_else(|| self.module_bindings.get(&symbol))
                        .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
                        .map(|l| l.r#type.clone())
                        .or_else(|| self.ty(member.expression()).ok());
                    // Fluent calls such as `text.split(',').map(...)` have a
                    // call-expression receiver whose symbol can point at the
                    // invoked member rather than an owning local. The checker
                    // result is authoritative when it proves a concrete array
                    // view, so do not let that incidental symbol shadow it.
                    let checked_receiver = self.ty(member.expression()).ok();
                    // A JavaScript local deliberately kept erased (one slot
                    // holding a list, then a Buffer, then a string in
                    // concat-stream) keeps its dynamic receiver; the checker's
                    // flow view of that slot is not its native storage.
                    let erased_local = member.expression().kind() == SyntaxKind::Identifier
                        && parameter_abi::is_javascript(member)
                        && receiver_type == Some(Type::Dyn)
                        && self
                            .bindings
                            .get(&symbol)
                            .or_else(|| {
                                self.outer.iter().rev().find_map(|scope| scope.get(&symbol))
                            })
                            .is_some_and(|local| local.r#type == Type::Dyn);
                    if erased_local
                        && member.name().text() == "concat"
                        && checked_receiver == Some(Type::String)
                    {
                        let owner = self.expression(member.expression())?;
                        return self.erased_concat_call(node, member, owner);
                    }
                    if !erased_local
                        && checked_receiver
                            .as_ref()
                            .is_some_and(|ty| self.array_view(ty))
                    {
                        receiver_type = checked_receiver;
                    }
                    if !erased_local
                        && matches!(receiver_type, Some(Type::Dyn | Type::Union { .. }))
                    {
                        let checked = self.ty(member.expression()).ok();
                        // Flow guards such as Array.isArray can refine an
                        // erased binding to an owning array. Conversely, a JS
                        // implementation can be checked as `any` while its
                        // declaration ABI retains a nullable array. Prefer the
                        // concrete view and never replace one with Dyn.
                        if !matches!(checked, Some(Type::Dyn) | None) {
                            receiver_type = checked;
                        }
                    }
                    if matches!(receiver_type, Some(Type::Dyn))
                        && Self::supported_array_method(member.name().text())
                    {
                        // In unannotated JavaScript the checker can leave a
                        // fluent intermediate as `any` even though lowering
                        // its receiver proves an owning native array (for
                        // example `stringValue.split(',').map(...)`). Probe on
                        // an isolated graph so no effects or helper demands are
                        // committed, then let the normal array path lower the
                        // real expression exactly once.
                        let represented_array = {
                            let mut probe = self.diagnostic_fork();
                            probe
                                .expression(member.expression())
                                .is_ok_and(|value| probe.array_view(&value.ty()))
                        };
                        if represented_array {
                            return self.array_call(node);
                        }
                    }
                    if receiver_type.as_ref().is_some_and(|ty| self.array_view(ty)) {
                        return self.array_call(node);
                    }
                    if matches!(receiver_type, Some(Type::Record { shape_id }) if self.records[shape_id].tuple)
                    {
                        return match member.name().text() {
                            "join" => self.array_join(node),
                            "includes" => self.tuple_includes(node),
                            // `records.every(...)` on a settled-results tuple
                            // (grpc-js): an erased tuple is a live array for the
                            // standard callback methods.
                            "every" | "some" | "map" | "filter" | "forEach" | "reduce" | "find"
                            | "findIndex" | "indexOf" | "slice" | "concat"
                                if node.arguments().iter().all(|argument| {
                                    argument.kind() != SyntaxKind::SpreadElement
                                }) =>
                            {
                                let receiver = self.expression(member.expression())?;
                                let receiver =
                                    self.coerce(receiver, Type::Dyn, member.expression())?;
                                let args = self.dynamic_call_arguments(node)?;
                                let method = member.name().text().to_string();
                                Ok(Expr::DynInvoke {
                                    recv: Box::new(receiver),
                                    callee_name: method.clone(),
                                    method,
                                    optional: false,
                                    args,
                                    r#type: Type::Dyn,
                                    loc: self.loc(node),
                                })
                            }
                            _ => Err(self.refuse(node, "tuple method is not ported")),
                        };
                    }
                    if let Some(expected @ Type::Map { .. }) = receiver_type.clone() {
                        let mut receiver = self.expression(member.expression())?;
                        if receiver.ty() != expected {
                            receiver = self.coerce(receiver, expected, member.expression())?;
                        }
                        return self.map_intrinsic(
                            node,
                            receiver,
                            member.name().text(),
                            node.arguments().into_iter().collect(),
                        );
                    }
                    if matches!(receiver_type, Some(Type::Set { .. }))
                        || matches!(self.ty(member.expression()), Ok(Type::Set { .. }))
                    {
                        let expected = receiver_type
                            .clone()
                            .or_else(|| self.ty(member.expression()).ok())
                            .filter(|ty| matches!(ty, Type::Set { .. }));
                        let mut receiver = self.expression(member.expression())?;
                        if let Some(expected) = expected
                            && receiver.ty() != expected
                        {
                            receiver = self.coerce(receiver, expected, member.expression())?;
                        }
                        return self.set_intrinsic(
                            node,
                            receiver,
                            member.name().text(),
                            node.arguments().into_iter().collect(),
                        );
                    }
                }
                if self.ambient_fetch_call(node) {
                    // `fetch(...)` and `globalThis.fetch(...)` resolve to the
                    // same identity-bearing host callable. Lower both through
                    // the represented global value so Promise/Response
                    // identity remains intact without a source call target.
                    return self.call_value(node);
                }
                if member.kind() == SyntaxKind::Identifier {
                    let native = self.native_symbol(member);
                    if let Some((module, name)) = self.native_functions.get(&native).cloned() {
                        return self.native_call(node, module, &name);
                    }
                    let symbol = self.symbol(member);
                    if self.bindings.contains_key(&symbol)
                        || self.module_bindings.contains_key(&symbol)
                        || self.outer.iter().any(|scope| scope.contains_key(&symbol))
                    {
                        return self.call_value(node);
                    }
                } else if matches!(
                    member.kind(),
                    SyntaxKind::ParenthesizedExpression
                        | SyntaxKind::AsExpression
                        | SyntaxKind::TypeAssertionExpression
                        | SyntaxKind::SatisfiesExpression
                        | SyntaxKind::NonNullExpression
                        | SyntaxKind::ElementAccessExpression
                        | SyntaxKind::CallExpression
                        | SyntaxKind::ArrowFunction
                        | SyntaxKind::FunctionExpression
                ) {
                    return self.call_value(node);
                }
                if node
                    .arguments()
                    .into_iter()
                    .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
                {
                    // Specialized native adapters above have already had the
                    // opportunity to claim this call. Imported namespace
                    // functions still need JavaScript's runtime-sized spread
                    // semantics, so invoke their represented callable value
                    // through the shared spread boundary instead of forcing a
                    // fixed declaration ABI in the direct-symbol path below.
                    return self.call_value(node);
                }
                if member.kind() == SyntaxKind::PropertyAccessExpression {
                    let receiver = member.expression();
                    let owned = if receiver.kind() == SyntaxKind::Identifier {
                        let symbol = self.symbol(receiver);
                        self.commonjs_import(receiver).is_some()
                            || self.bindings.contains_key(&symbol)
                            || self.module_bindings.contains_key(&symbol)
                            || self.outer.iter().any(|scope| scope.contains_key(&symbol))
                            || self.functions.source_node(symbol).is_some()
                            || matches!(self.ty(receiver), Ok(Type::Classval { .. }))
                            || (receiver.text() == "AbortSignal" && self.ambient_reference(symbol))
                    } else {
                        !self.module_namespace(receiver)
                    };
                    let checked_receiver = self.ty(receiver);
                    // A structural interface view whose owning storage is an
                    // erased class instance (`this.cache` holding `new
                    // LRUCache()`): invoke the method on that receiver so the
                    // callee observes it as `this`, then check the result view.
                    // Also an array view over an erased JavaScript slot
                    // (concat-stream's `strings.toString('utf8')`).
                    if matches!(
                        checked_receiver,
                        Ok(Type::Record { .. } | Type::Union { .. } | Type::Array { .. })
                    ) && (receiver.kind() == SyntaxKind::Identifier
                        || (receiver.kind() == SyntaxKind::PropertyAccessExpression
                            && receiver.expression().kind() == SyntaxKind::ThisKeyword))
                        && member.name().kind() == SyntaxKind::Identifier
                        && !node
                            .arguments()
                            .into_iter()
                            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
                    {
                        let restore = self.scope_checkpoint();
                        let recv = self.expression(receiver)?;
                        // A flow fact can read an erased JavaScript slot as its
                        // last assigned kind (`strings = Buffer.concat(...)`);
                        // the slot itself is dynamic, so invoke on the value.
                        let erased_binding = receiver.kind() == SyntaxKind::Identifier
                            && parameter_abi::is_javascript(receiver)
                            && matches!(checked_receiver, Ok(Type::Array { .. }))
                            && {
                                let symbol = self.symbol(receiver);
                                self.bindings
                                    .get(&symbol)
                                    .or_else(|| {
                                        self.outer.iter().rev().find_map(|scope| scope.get(&symbol))
                                    })
                                    .is_some_and(|local| local.r#type == Type::Dyn)
                            };
                        let recv = if erased_binding {
                            // Read the slot itself, not the checker's
                            // narrowed array view of it.
                            let local = self.binding(receiver)?;
                            Expr::VarRef {
                                local_id: local.id,
                                r#type: local.r#type,
                                loc: self.loc(receiver),
                            }
                        } else {
                            recv
                        };
                        if recv.ty() == Type::Dyn {
                            let args = node
                                .arguments()
                                .into_iter()
                                .map(|argument| self.expected_expression(argument, Type::Dyn))
                                .collect::<Result<Vec<_>, _>>()?;
                            let value = Expr::DynInvoke {
                                recv: Box::new(recv),
                                method: member.name().text().into(),
                                callee_name: destructuring::spelled(member),
                                optional: false,
                                args,
                                r#type: Type::Dyn,
                                loc: loc.clone(),
                            };
                            // `Array.isArray(stack) && stack.slice(2)` (pino's
                            // getCallers): the checker's `string & any[]` view
                            // cannot select which member runs, so the live
                            // result stays dynamic.
                            let receiver_type =
                                self.checker.get_type_at_location(member.expression());
                            let intersection = self
                                .checker
                                .ty(receiver_type)
                                .flags
                                .intersects(TypeFlags::INTERSECTION);
                            return match self.ty(node) {
                                Ok(Type::Dyn | Type::Void | Type::Undefined | Type::Null)
                                | Err(_) => Ok(value),
                                Ok(_) if intersection => Ok(value),
                                // A function with properties, such as the one
                                // `util.debuglog` returns, stays that function.
                                Ok(Type::Record { shape_id })
                                    if self.callables.contains_key(&shape_id)
                                        && parameter_abi::is_javascript(node) =>
                                {
                                    Ok(value)
                                }
                                Ok(view) => self.coerce(value, view, node),
                            };
                        }
                        restore(self);
                    }
                    // `dispatcher.close().then(...)` where JavaScript infers
                    // `Promise | undefined` for the override: invoke the
                    // method on the receiver rather than extracting `then`.
                    let promise_union = matches!(
                        member.name().text(),
                        "then" | "catch" | "finally"
                    ) && matches!(&checked_receiver, Ok(Type::Union { union_id })
                            if self.unions[*union_id].arms.iter().any(|arm| matches!(arm, Type::Promise { .. })));
                    if owned
                        && (promise_union
                            || matches!(
                                checked_receiver,
                                Ok(Type::Dyn | Type::Map { .. } | Type::Promise { .. })
                            ))
                    {
                        let mut recv = self.expression(receiver)?;
                        if matches!(recv.ty(), Type::Map { .. }) {
                            return self.map_intrinsic(
                                node,
                                recv,
                                member.name().text(),
                                node.arguments().into_iter().collect(),
                            );
                        }
                        if matches!(checked_receiver, Ok(Type::Dyn)) && recv.ty() != Type::Dyn {
                            // The checker deliberately erases `this` for dynamic JavaScript
                            // fields (for example a class field initialized to null and
                            // replaced with a callback in the constructor).  The represented
                            // receiver still carries the exact native class ABI, so project it
                            // through NativeValue before looking up and invoking the runtime
                            // property.  This keeps JavaScript's receiver identity and avoids
                            // trusting the stale initializer type of the member itself.
                            recv = self.coerce(recv, Type::Dyn, receiver)?;
                        }
                        if recv.ty() == Type::Dyn {
                            let source_arguments = node.arguments().into_iter().collect::<Vec<_>>();
                            if source_arguments
                                .iter()
                                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
                            {
                                let mut stmts = Vec::new();
                                let recv = self.update_temp(recv, &mut stmts, receiver);
                                let args = self.array_spread_elements(
                                    node,
                                    source_arguments,
                                    Type::Array {
                                        elem: Box::new(Type::Dyn),
                                    },
                                )?;
                                let method = Expr::StrLit {
                                    value: member.name().text().into(),
                                    r#type: Type::String,
                                    loc: self.loc(member.name()),
                                };
                                return Ok(Expr::Sequence {
                                    stmts,
                                    result: Box::new(Expr::LibCall {
                                        r#fn: "dyn.invokeSpread".into(),
                                        args: vec![recv, method, args],
                                        r#type: Type::Dyn,
                                        loc: loc.clone(),
                                    }),
                                    r#type: Type::Dyn,
                                    loc,
                                });
                            }
                            let args = source_arguments
                                .into_iter()
                                .map(|a| self.expected_expression(a, Type::Dyn))
                                .collect::<Result<Vec<_>, _>>()?;
                            let callee_name = destructuring::spelled(member);
                            return Ok(Expr::DynInvoke {
                                recv: Box::new(recv),
                                method: member.name().text().into(),
                                callee_name,
                                optional: false,
                                args,
                                r#type: Type::Dyn,
                                loc,
                            });
                        }
                    }
                    if owned {
                        let checked = self.ty(member);
                        let checked_receiver = self.ty(member.expression()).ok();
                        let callable = match checked {
                            Ok(Type::Func { .. } | Type::Dyn) => true,
                            Ok(Type::Record { shape_id }) => self.callables.contains_key(&shape_id),
                            Ok(Type::Union { union_id })
                                if self.directly_truthy_selected_property(member) =>
                            {
                                self.unions[union_id]
                                    .arms
                                    .iter()
                                    .any(|arm| matches!(arm, Type::Func { .. }))
                                    && self.unions[union_id].arms.iter().all(|arm| {
                                        matches!(
                                            arm,
                                            Type::Func { .. }
                                                | Type::Null
                                                | Type::Undefined
                                                | Type::Void
                                        )
                                    })
                            }
                            _ => match checked_receiver.as_ref() {
                                Some(Type::Record { shape_id }) => self.records[*shape_id]
                                    .fields
                                    .iter()
                                    .find(|field| field.name == member.name().text())
                                    .is_some_and(|field| match &field.r#type {
                                        Type::Func { .. } | Type::Dyn => true,
                                        Type::Record { shape_id } => {
                                            self.callables.contains_key(shape_id)
                                        }
                                        _ => false,
                                    }),
                                _ => false,
                            },
                        };
                        if callable {
                            if let Some(receiver_type @ Type::Union { .. }) = &checked_receiver
                                && self.directly_truthy_selected_property(member)
                            {
                                self.classes.defer_dynamic_method_for_type(
                                    receiver_type,
                                    member.name().text(),
                                    &self.unions,
                                );
                            }
                            return self.call_value(node);
                        }
                    }
                }
                let symbol_node = if member.kind() == SyntaxKind::PropertyAccessExpression {
                    member.name()
                } else {
                    member
                };
                // A namespace identifier has no runtime evaluation. Other
                // receivers can have side effects and cannot be discarded.
                let namespace_call = member.kind() == SyntaxKind::PropertyAccessExpression
                    && self.module_namespace(member.expression());
                if member.kind() == SyntaxKind::Identifier || namespace_call {
                    let canonical = self.call_target(member, &mut HashSet::new());
                    let symbol = if canonical == 0 {
                        self.symbol(symbol_node)
                    } else {
                        canonical
                    };
                    if (namespace_call && self.module_bindings.contains_key(&symbol))
                        || (self.functions.contains(symbol)
                            && self
                                .module_bindings
                                .get(&symbol)
                                .is_some_and(|cell| cell.mutable && cell.r#type == Type::Dyn))
                    {
                        return self.call_value(node);
                    }
                    if let Some(mut signature) =
                        self.request_function(symbol, node, functions::UseKind::Call)?
                    {
                        let mut changed = false;
                        if !node
                            .arguments()
                            .into_iter()
                            .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
                        {
                            for (index, argument) in node.arguments().into_iter().enumerate() {
                                if index < signature.params.len()
                                    && self.standard_map_values_call(argument)
                                {
                                    if signature.params[index].r#type != Type::Dyn {
                                        signature.params[index].r#type = Type::Dyn;
                                        changed = true;
                                    }
                                    continue;
                                }
                                let planned = self.planned_argument_type(argument);
                                let expected = signature
                                    .params
                                    .get(index)
                                    .map(|param| param.r#type.clone());
                                if matches!(&planned, Some(Type::Object { .. }))
                                    && matches!(&expected, Some(Type::Record { .. }))
                                {
                                    // A nominal class can implement a public
                                    // structural interface without becoming a
                                    // copied record.  Use NativeValue as the
                                    // function's owning ABI so class and plain
                                    // record callers share identity-preserving
                                    // property access in the implementation.
                                    signature.params[index].r#type = Type::Dyn;
                                    changed = true;
                                    continue;
                                }
                                if argument.kind() == SyntaxKind::ObjectLiteralExpression
                                    && let Some(expected) = signature
                                        .params
                                        .get(index)
                                        .map(|param| param.r#type.clone())
                                    && let Some(actual) =
                                        self.instance_preserving_literal_type(argument, expected)?
                                {
                                    signature.params[index].r#type = actual;
                                    changed = true;
                                    continue;
                                }
                                let expected =
                                    signature.params.get(index).map(|param| &param.r#type);
                                if !(signature.rest && index + 1 == signature.params.len())
                                    && planned.as_ref().zip(expected).is_some_and(
                                        |(actual, expected)| {
                                            !self.contextual_result_compatible(actual, expected)
                                        },
                                    )
                                {
                                    signature.params[index].r#type = Type::Dyn;
                                    changed = true;
                                    continue;
                                }
                                let actual = planned.and_then(|ty| match expected {
                                    Some(
                                        expected @ (Type::Generator { r#async: false, .. }
                                        | Type::Union { .. }),
                                    ) => self.synchronous_iterable_argument(ty, expected),
                                    Some(Type::Record { .. }) => {
                                        self.synchronous_generator_argument(ty)
                                    }
                                    _ => None,
                                });
                                if let Some(actual) = actual {
                                    signature.params[index].r#type = actual;
                                    changed = true;
                                }
                            }
                        }
                        // `await writeShellEnvAt(other, vars)` after an earlier call in the
                        // same body already lowered its arguments against the queued ABI
                        // (red-dev's recordShellEnv): widening that queued ABI would leave
                        // the earlier call passing the old slot types. When the queued ABI
                        // already accepts this call's arguments through checked conversions,
                        // keep it.
                        if changed
                            && !parameter_abi::is_javascript(node)
                            && let Some(queued) = self.functions.signature(symbol).cloned()
                            && !queued.rest
                            && queued.params.len() == signature.params.len()
                            && {
                                // Only where the checker proves each differing argument is
                                // the queued slot type (or one of its arms): a JavaScript
                                // argument of another kind still widens the ABI.
                                let arguments = node.arguments().into_iter().collect::<Vec<_>>();
                                queued.params.iter().zip(&signature.params).enumerate().all(
                                    |(index, (slot, requested))| {
                                        slot.r#type == requested.r#type
                                            // Iterable slots specialize per argument
                                            // generator; those still go through the
                                            // ordinary ABI replacement.
                                            || !matches!(
                                                (&slot.r#type, &requested.r#type),
                                                (Type::Generator { .. }, _) | (_, Type::Generator { .. })
                                            ) && arguments.get(index).is_some_and(|argument| {
                                                argument.kind() != SyntaxKind::SpreadElement
                                                    && self.ty(*argument).ok().is_some_and(|checked| {
                                                        checked != Type::Dyn
                                                            && (checked == slot.r#type
                                                                || matches!(&slot.r#type, Type::Union { union_id }
                                                                    if self.unions[*union_id].arms.contains(&checked)))
                                                    })
                                            })
                                    },
                                )
                            }
                            && {
                                let types = queued
                                    .params
                                    .iter()
                                    .map(|param| param.r#type.clone())
                                    .collect::<Vec<_>>();
                                let mut probe = self.diagnostic_fork();
                                probe.rest_call_arguments(node, &types, queued.rest).is_ok()
                            }
                        {
                            signature = queued;
                        } else if changed
                            && !self.functions.replace_queued(symbol, signature.clone())
                        {
                            let existing = self.functions.signature(symbol).unwrap().clone();
                            let arguments = node.arguments().into_iter().collect::<Vec<_>>();
                            let guarded = signature
                                .params
                                .iter()
                                .zip(&existing.params)
                                .enumerate()
                                .all(|(index, (requested, fixed))| {
                                    requested.r#type == fixed.r#type
                                        || arguments.get(index).is_some_and(|argument| {
                                            self.guarded_truthy_call_argument(
                                                *argument,
                                                &fixed.r#type,
                                            )
                                        })
                                        // `isTag(elem)` in Recker's matcher: the
                                        // argument's ABI is erased by JavaScript
                                        // callers, but the checker proves it is the
                                        // fixed class (or a subclass), so the call
                                        // keeps the ABI through a checked conversion.
                                        || (requested.r#type == Type::Dyn
                                            && matches!(&fixed.r#type, Type::Object { class_name: fixed_class }
                                                if arguments.get(index).is_some_and(|argument| {
                                                    matches!(self.ty(*argument), Ok(Type::Object { class_name })
                                                        if self.classes.subclass(&class_name, fixed_class))
                                                })))
                                        // `if (... && value) analyzeCSP(value)` with an
                                        // erased `value` (Recker's security grader): the
                                        // checker narrows it to exactly the fixed type,
                                        // so the call keeps the ABI through a check.
                                        || (requested.r#type == Type::Dyn
                                            && matches!(fixed.r#type, Type::String | Type::F64 | Type::Bool)
                                            && arguments.get(index).is_some_and(|argument| {
                                                self.ty(*argument).ok().as_ref() == Some(&fixed.r#type)
                                            }))
                                });
                            // `localPath(current, p.env)` and `releaseAgeExcludes(entries,
                            // AGENTS)` in red-dev: another call already fixed the ABI and
                            // this call's erased arguments convert to it through the
                            // ordinary checked argument path, so the call uses that ABI.
                            let guarded = guarded || {
                                let fixed_types = existing
                                    .params
                                    .iter()
                                    .map(|param| param.r#type.clone())
                                    .collect::<Vec<_>>();
                                let mut probe = self.diagnostic_fork();
                                probe
                                    .rest_call_arguments(node, &fixed_types, existing.rest)
                                    .is_ok()
                            };
                            if !guarded {
                                if std::env::var_os("JS_RUST_TRACE_ABI").is_some() {
                                    let types = existing
                                        .params
                                        .iter()
                                        .map(|param| param.r#type.clone())
                                        .collect::<Vec<_>>();
                                    let mut probe = self.diagnostic_fork();
                                    match probe.rest_call_arguments(node, &types, existing.rest) {
                                        Ok(arguments) => {
                                            eprintln!(
                                                "js-rust: fixed ABI argument probe succeeded: {arguments:#?}"
                                            );
                                            for argument in &arguments {
                                                if let Expr::DynCheck { value, r#type, .. } =
                                                    argument
                                                    && let Expr::DynFrom {
                                                        value: original, ..
                                                    } = value.as_ref()
                                                {
                                                    eprintln!(
                                                        "js-rust: ABI view source={} target={} invariant={:?} checked={:?}",
                                                        probe.contextual_type_description(
                                                            &original.ty()
                                                        ),
                                                        probe.contextual_type_description(r#type),
                                                        ir::record_views::view_pairs(
                                                            &original.ty(),
                                                            r#type,
                                                            &probe.records,
                                                            &probe.unions
                                                        ),
                                                        ir::record_views::dynamic_view_pairs(
                                                            &original.ty(),
                                                            r#type,
                                                            &probe.records,
                                                            &probe.unions
                                                        )
                                                    );
                                                }
                                            }
                                        }
                                        Err(error) => eprintln!(
                                            "js-rust: fixed ABI argument probe refused: {error}"
                                        ),
                                    }
                                }
                                let fixed = existing
                                    .params
                                    .iter()
                                    .map(|param| param.r#type.clone())
                                    .collect::<Vec<_>>();
                                let requested = signature
                                    .params
                                    .iter()
                                    .map(|param| param.r#type.clone())
                                    .collect::<Vec<_>>();
                                let source_name = if existing.node.name().is_nil() {
                                    "<anonymous>"
                                } else {
                                    existing.node.name().text()
                                };
                                return Err(self.refuse(
                                    node,
                                    &format!("function ABI was already fixed by an incompatible demand: function {} ({source_name}), source {}, fixed {:?}, requested {:?}", existing.name, existing.file, fixed, requested),
                                ));
                            }
                            // The short-circuit test and first argument read the
                            // same binding without an intervening operation. Let
                            // the call's checked projection use the existing ABI.
                            signature = existing;
                        }
                        if namespace_call && receivers::reads_this(signature.node) {
                            return Err(self.refuse(
                                node,
                                "namespace method this requires a native namespace receiver",
                            ));
                        }
                        let types = signature
                            .params
                            .iter()
                            .map(|p| p.r#type.clone())
                            .collect::<Vec<_>>();
                        if std::env::var_os("JS_RUST_TRACE_DIRECT_CALLS").is_some()
                            && self
                                .file
                                .replace('\\', "/")
                                .ends_with("/zod/v4/classic/schemas.js")
                            && (18_500..18_900).contains(&node.pos())
                        {
                            eprintln!(
                                "js-rust: direct call {}:{}..{} target={} symbol={} params={types:?} result={:?}",
                                self.file,
                                node.pos(),
                                node.end(),
                                symbol_node.text(),
                                symbol,
                                signature.return_type,
                            );
                        }
                        let args = self.rest_call_arguments(node, &types, signature.rest)?;
                        // An adopted ABI (`writeShellEnvAt(home, vars)` in red-dev, where
                        // `home` is still the `string | undefined` binding and the fixed
                        // slot is dynamic) receives each argument in its slot type.
                        let fixed = if signature.rest {
                            types.len().saturating_sub(1)
                        } else {
                            types.len()
                        };
                        let args = args
                            .into_iter()
                            .enumerate()
                            .map(|(index, arg)| match types.get(index) {
                                // Only dynamic and union slots: a synchronous iterable slot
                                // keeps the specialized generator argument the call path chose.
                                Some(slot)
                                    if index < fixed
                                        && arg.ty() != *slot
                                        && matches!(slot, Type::Dyn | Type::Union { .. }) =>
                                {
                                    self.coerce(arg, slot.clone(), node)
                                }
                                _ => Ok(arg),
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        return Ok(Expr::Call {
                            callee: signature.name,
                            args,
                            r#type: signature.return_type,
                            loc,
                        });
                    }
                }
                if std::env::var_os("JS_RUST_TRACE_CALL_TARGETS").is_some() {
                    let checked = self.ty(member);
                    let receiver = if member.kind() == SyntaxKind::PropertyAccessExpression {
                        Some(self.ty(member.expression()))
                    } else {
                        None
                    };
                    let receiver_arms = receiver.as_ref().and_then(|result| match result {
                        Ok(Type::Union { union_id }) => Some(self.unions[*union_id].arms.clone()),
                        _ => None,
                    });
                    let file = self.file.clone();
                    eprintln!(
                        "js-rust: unresolved call target {:?} at {}:{}..{} checked={:?} receiver={:?} arms={:?}",
                        member.kind(),
                        file,
                        node.pos(),
                        node.end(),
                        checked,
                        receiver,
                        receiver_arms,
                    );
                }
                {
                    // `new Function('return 2n ** 32n')()` (ssh2, under
                    // try/catch): the constructor throws JSR1031 before the
                    // call, which goes through the callable value.
                    let source = primitives::primitive_source(member);
                    if source.kind() == SyntaxKind::NewExpression
                        && source.expression().kind() == SyntaxKind::Identifier
                        && self.standard_function_constructor_origin(
                            source.expression(),
                            &mut HashSet::new(),
                        )
                    {
                        return self.call_value(node);
                    }
                }
                if member.kind() == SyntaxKind::PropertyAccessExpression
                    && node
                        .arguments()
                        .iter()
                        .all(|argument| argument.kind() != SyntaxKind::SpreadElement)
                    && {
                        let mut root = member.expression();
                        while root.kind() == SyntaxKind::PropertyAccessExpression {
                            root = root.expression();
                        }
                        root.kind() == SyntaxKind::Identifier
                            && root.text() != "File"
                            && (self.unavailable_ambient_typeof(root)
                                || self.webassembly_global(root))
                    }
                {
                    // `WebAssembly.instantiate(bytes, imports)` with the host
                    // facility absent from native binaries: reading the root
                    // throws the ReferenceError Node throws for a missing
                    // global, before any argument is evaluated.
                    let recv = self.expression(member.expression())?;
                    let recv = self.coerce(recv, Type::Dyn, member.expression())?;
                    let args = self.dynamic_call_arguments(node)?;
                    let method = member.name().text().to_string();
                    return Ok(Expr::DynInvoke {
                        recv: Box::new(recv),
                        callee_name: method.clone(),
                        method,
                        optional: false,
                        args,
                        r#type: Type::Dyn,
                        loc,
                    });
                }
                // `bufferUtil.mask(...)` where `bufferUtil` holds the result of
                // an optional `require('bufferutil')` (ws), or any receiver
                // that lowers to an erased value: an ordinary dynamic call.
                if member.kind() == SyntaxKind::PropertyAccessExpression
                    && member.name().kind() == SyntaxKind::Identifier
                    && node
                        .arguments()
                        .iter()
                        .all(|argument| argument.kind() != SyntaxKind::SpreadElement)
                {
                    // `this.relay = null; this.relay = (client) => ...`: the
                    // property holds a function or nothing, and its value at
                    // the time of the call decides.
                    let stored_callable = parameter_abi::is_javascript(node)
                        && matches!(self.ty(member), Ok(Type::Union { union_id })
                            if self.unions[union_id].arms.iter().any(|arm| matches!(arm, Type::Func { .. })));
                    let mut probe = self.diagnostic_fork();
                    // A `string | string[]` slot (protobufjs's lookup path)
                    // erases to the live string or array for dispatch.
                    let erasable = |lowerer: &Self, ty: &Type| match ty {
                        Type::Dyn => true,
                        Type::Union { union_id } => {
                            let arms = &lowerer.unions[*union_id].arms;
                            arms.iter().all(|arm| {
                                matches!(arm, Type::String | Type::Array { .. } | Type::Undefined | Type::Null)
                            })
                                // `registry.register(stream, worker)` where thread-stream
                                // picks `global.FinalizationRegistry || FakeFinalizationRegistry`:
                                // each heap arm answers the method on its own value.
                                || arms.iter().all(|arm| {
                                    matches!(arm, Type::Object { .. } | Type::Record { .. })
                                })
                        }
                        _ => false,
                    };
                    if probe.expression(member.expression()).is_ok_and(|value| {
                        erasable(self, &value.ty())
                            || (stored_callable
                                && matches!(value.ty(), Type::Object { .. } | Type::Record { .. }))
                    }) {
                        let recv = self.expression(member.expression())?;
                        let recv = self.coerce(recv, Type::Dyn, member.expression())?;
                        let args = self.dynamic_call_arguments(node)?;
                        let method = member.name().text().to_string();
                        return Ok(Expr::DynInvoke {
                            recv: Box::new(recv),
                            callee_name: destructuring::spelled(member),
                            method,
                            optional: false,
                            args,
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                // `isValidUTF8(buf)` where the binding holds an optional
                // `require('utf-8-validate')` (ws): a dynamic call.
                if member.kind() == SyntaxKind::Identifier
                    && node
                        .arguments()
                        .iter()
                        .all(|argument| argument.kind() != SyntaxKind::SpreadElement)
                {
                    let mut probe = self.diagnostic_fork();
                    if probe
                        .expression(member)
                        .is_ok_and(|value| value.ty() == Type::Dyn)
                    {
                        let callee = self.expression(member)?;
                        let args = self.dynamic_call_arguments(node)?;
                        return Ok(Expr::DynCall {
                            callee: Box::new(callee),
                            callee_name: member.text().into(),
                            args,
                            r#type: Type::Dyn,
                            loc,
                        });
                    }
                }
                Err(self.refuse(node, "call target has no native representation"))
            }
            _ => Err(self.refuse(node, "expression is not ported")),
        }
    }
}

/// `["x", "y"] as const`: an array literal whose elements cannot change.
fn const_asserted_array(initializer: Node) -> bool {
    let mut node = initializer;
    while !node.is_nil() && node.kind() == SyntaxKind::ParenthesizedExpression {
        node = node.expression();
    }
    !node.is_nil()
        && node.kind() == SyntaxKind::AsExpression
        && node.type_().text() == "const"
        && primitives::primitive_source(node.expression()).kind()
            == SyntaxKind::ArrayLiteralExpression
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_snapshots_isolate_mutations_and_restore_the_prior_layout() {
        let original = Snapshot::from(vec![Type::String]);
        let mut probe = original.clone();
        assert!(std::rc::Rc::ptr_eq(&probe.0, &original.0));
        probe.push(Type::Bool);
        let mut nested = probe.clone();
        nested[0] = Type::Dyn;
        assert_eq!(nested.into_inner(), vec![Type::Dyn, Type::Bool]);
        assert_eq!(probe.into_inner(), vec![Type::String, Type::Bool]);
        assert_eq!(original.into_inner(), vec![Type::String]);
    }

    #[test]
    fn extended_windows_paths_reach_the_frontend_as_canonical_paths() {
        assert_eq!(
            path_for_frontend(Path::new(r"\\?\C:\code\entry.ts")),
            "C:/code/entry.ts"
        );
        assert_eq!(
            path_for_frontend(Path::new(r"\\?\UNC\server\share\entry.ts")),
            "//server/share/entry.ts"
        );
    }
}
