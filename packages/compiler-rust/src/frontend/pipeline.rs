use super::*;
use serde::Serialize;

fn reconcile_dynamic_call_arguments(
    functions: &mut [Function],
    can_erase: impl Fn(&Type) -> bool,
) -> usize {
    let final_parameters = functions
        .iter()
        .map(|function| {
            (
                function.name.clone(),
                function
                    .params
                    .iter()
                    .map(|parameter| parameter.r#type.clone())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut reconciled = 0;
    for function in functions {
        ir::walk_mut::function(function, &mut |expression| {
            let Expr::Call {
                callee, args, loc, ..
            } = expression
            else {
                return;
            };
            let Some(parameters) = final_parameters.get(callee.as_str()) else {
                return;
            };
            for (argument, parameter) in args.iter_mut().zip(parameters) {
                let actual = argument.ty();
                if *parameter == Type::Dyn
                    && matches!(
                        actual,
                        Type::Bytes { .. }
                            | Type::Array { .. }
                            | Type::Object { .. }
                            | Type::Record { .. }
                            | Type::Union { .. }
                            | Type::F64
                            | Type::String
                            | Type::Bool
                            | Type::Generator { r#async: false, .. }
                    )
                    && can_erase(&actual)
                {
                    *argument = Expr::DynFrom {
                        value: Box::new(argument.clone()),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    };
                    reconciled += 1;
                }
            }
        });
    }
    reconciled
}

/// A closure value can be created while its target still has the ABI of an
/// earlier demand; a later demand may widen parameters to Dyn. Keep the
/// closure's published ABI and route it through an adapter that boxes each
/// widened argument once and calls the final function.
fn reconcile_closure_signatures(
    functions: &mut Vec<Function>,
    can_erase: impl Fn(&Type) -> bool,
) -> usize {
    let finals = functions
        .iter()
        .map(|function| (function.name.clone(), function.clone()))
        .collect::<HashMap<_, _>>();
    let mut adapters: Vec<(String, Type, String)> = Vec::new();
    let mut created: Vec<Function> = Vec::new();
    let mut reconciled = 0;
    for function in functions.iter_mut() {
        ir::walk_mut::function(function, &mut |expression| {
            let Expr::Closure {
                fn_name,
                captures,
                r#type,
                loc,
            } = expression
            else {
                return;
            };
            let Some(target) = finals.get(fn_name.as_str()) else {
                return;
            };
            let Type::Func { params, ret, rest } = r#type.clone() else {
                return;
            };
            let final_params = target
                .params
                .iter()
                .map(|p| p.r#type.clone())
                .collect::<Vec<_>>();
            if params == final_params && *ret == target.call_result() && rest == target.rest {
                return;
            }
            let compatible = captures.is_empty()
                && target
                    .captures
                    .as_ref()
                    .is_none_or(|captures| captures.is_empty())
                && !rest
                && !target.rest
                && *ret == target.call_result()
                && params.len() == final_params.len()
                && params
                    .iter()
                    .zip(&final_params)
                    .all(|(old, new)| old == new || (*new == Type::Dyn && can_erase(old)));
            if !compatible {
                return;
            }
            let name = if let Some((_, _, name)) = adapters
                .iter()
                .find(|(callee, ty, _)| callee == fn_name && *ty == *r#type)
            {
                name.clone()
            } else {
                let name = format!("{fn_name}$abi{}", adapters.len());
                let parameters = params
                    .iter()
                    .enumerate()
                    .map(|(index, ty)| Param {
                        local_id: format!("p{index}"),
                        name: format!("arg{index}"),
                        r#type: ty.clone(),
                    })
                    .collect::<Vec<_>>();
                let args = parameters
                    .iter()
                    .zip(&final_params)
                    .map(|(parameter, target_type)| {
                        let read = Expr::VarRef {
                            local_id: parameter.local_id.clone(),
                            r#type: parameter.r#type.clone(),
                            loc: loc.clone(),
                        };
                        if parameter.r#type == *target_type {
                            read
                        } else {
                            Expr::DynFrom {
                                value: Box::new(read),
                                r#type: Type::Dyn,
                                loc: loc.clone(),
                            }
                        }
                    })
                    .collect::<Vec<_>>();
                let call = Expr::Call {
                    callee: fn_name.clone(),
                    args,
                    r#type: target.call_result(),
                    loc: loc.clone(),
                };
                let body = if target.call_result() == Type::Void {
                    vec![
                        Stmt::Expression {
                            expr: call,
                            loc: loc.clone(),
                        },
                        Stmt::Return {
                            value: None,
                            loc: loc.clone(),
                        },
                    ]
                } else {
                    vec![Stmt::Return {
                        value: Some(call),
                        loc: loc.clone(),
                    }]
                };
                created.push(Function {
                    is_async: false,
                    generator: None,
                    adopts: None,
                    rest: false,
                    name: name.clone(),
                    locals: parameters
                        .iter()
                        .map(|parameter| Local {
                            id: parameter.local_id.clone(),
                            name: parameter.name.clone(),
                            r#type: parameter.r#type.clone(),
                            mutable: false,
                            boxed: false,
                        })
                        .collect(),
                    params: parameters,
                    captures: None,
                    return_type: target.call_result(),
                    body,
                    loc: loc.clone(),
                });
                adapters.push((fn_name.clone(), r#type.clone(), name.clone()));
                name
            };
            *fn_name = name;
            reconciled += 1;
        });
    }
    functions.extend(created);
    reconciled
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticUnit {
    file: String,
    start: i32,
    end: i32,
    kind: String,
    diagnostic: Option<String>,
    diagnostics: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsyncModuleDiagnostic {
    file: String,
    has_top_level_await: bool,
    in_static_import_cycle: bool,
    await_sites: Vec<module_graph::AwaitSite>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    kind: &'static str,
    schema_version: u32,
    compiler: &'static str,
    engine: &'static str,
    frontend_revision: &'static str,
    entry: String,
    project: Option<String>,
    scope: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    selected_files: Vec<String>,
    analyzed_units: usize,
    available_units: usize,
    start_unit: usize,
    skipped_commonjs_modules: usize,
    truncated: bool,
    declaration_catalog_skipped: bool,
    global_inventories_skipped: bool,
    typescript_diagnostics: Vec<String>,
    planning_diagnostics: Vec<String>,
    diagnostic_groups: std::collections::BTreeMap<String, Vec<usize>>,
    modules_reaching_top_level_await: Vec<AsyncModuleDiagnostic>,
    pub(crate) source_modules: Vec<ir::SourceModule>,
    units: Vec<DiagnosticUnit>,
}

enum Outcome {
    Module(Module),
    Diagnostics(Diagnostics),
}

#[cfg(test)]
pub fn lower(
    input: &Path,
    work: &Path,
    project: Option<&Path>,
    allow_semantic_errors: bool,
) -> Result<Module, String> {
    lower_with_profile(input, work, project, allow_semantic_errors, None)
}

pub fn lower_with_profile(
    input: &Path,
    work: &Path,
    project: Option<&Path>,
    allow_semantic_errors: bool,
    profile: Option<&Path>,
) -> Result<Module, String> {
    match lower_internal(input, work, project, None, allow_semantic_errors, profile)? {
        Outcome::Module(module) => Ok(module),
        Outcome::Diagnostics(_) => unreachable!("ordinary lowering produces a module"),
    }
}

#[derive(Default)]
pub struct DiagnosticOptions {
    pub max_units: usize,
    pub linked: bool,
    pub with_declarations: bool,
    pub start_unit: usize,
    pub files: Vec<String>,
}

pub fn diagnose(
    input: &Path,
    work: &Path,
    project: Option<&Path>,
    options: DiagnosticOptions,
) -> Result<Diagnostics, String> {
    match lower_internal(input, work, project, Some(options), false, None)? {
        Outcome::Diagnostics(report) => Ok(report),
        Outcome::Module(_) => unreachable!("diagnostic lowering never produces a module"),
    }
}

fn lower_internal(
    input: &Path,
    work: &Path,
    project: Option<&Path>,
    diagnostic: Option<DiagnosticOptions>,
    allow_semantic_errors: bool,
    profile: Option<&Path>,
) -> Result<Outcome, String> {
    if input.to_str().is_none() {
        return Err("JSRN0001: non-Unicode input paths are not ported".into());
    }
    let source = path_for_frontend(input);
    let crate::project::Loaded {
        options,
        checked,
        console_prelude,
    } = crate::trace_phase("frontend project load", || {
        crate::project::load(input, work, project)
    })?;
    // Keep the checked program only until an execution view has been built.
    // Large applications otherwise retain checked, execution, and contract
    // checker tables at the same time, even though lowering reads only the
    // execution view after this point.
    let mut checked_scope = Some(source_frontend::core::enter_program(Some(checked)));
    crate::trace_phase("frontend binding", || {
        program::bind_all();
        Ok(())
    })?;
    let typescript_diagnostics = crate::trace_phase("frontend type checking", || {
        check_program(diagnostic.is_some() || allow_semantic_errors)
    })?;
    if diagnostic.is_none() && allow_semantic_errors && !typescript_diagnostics.is_empty() {
        eprintln!(
            "js-rust: proceeding past {} semantic TypeScript diagnostic(s) by explicit request; native lowering and IR validation remain required",
            typescript_diagnostics.len()
        );
        for diagnostic in &typescript_diagnostics {
            eprintln!("{diagnostic}");
        }
    }
    // Only the separate execution view can see the generated module.
    let dispatch = profile
        .map(|path| function_profiles::prepare(path, work))
        .transpose()?;
    let execution = crate::trace_phase("frontend execution view", || {
        let mut opts = options.clone();
        if let Some(file) = &dispatch {
            let mut roots = opts.config.parsed_config.file_names.clone();
            roots.push(file.clone());
            opts.config = std::rc::Rc::new(opts.config.with_file_names(roots));
        }
        Ok((dispatch.is_some() || needs_execution_view())
            .then(|| crate::project::execution_view(opts)))
    })?;
    if execution.is_some() {
        drop(checked_scope.take());
        source_frontend::program::release_program(checked);
    }
    let _execution_scope =
        execution.map(|program| source_frontend::core::enter_program(Some(program)));
    let catalog = crate::trace_phase("frontend declaration snapshot", || {
        if execution.is_some() {
            crate::trace_phase("frontend execution binding", || {
                program::bind_all();
                Ok(())
            })?;
            let syntax = crate::trace_phase("frontend execution syntax", || {
                Ok(program::get_syntactic_diagnostics(Node::NIL))
            })?;
            if !syntax.is_empty() {
                return Err(syntax
                    .iter()
                    .map(program::format_diagnostic)
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            // The full declaration-contract catalog walks every implementation
            // and declaration reachable through max-depth node_modules. It is
            // required to emit authoritative IR, but it used to make a
            // diagnostic page pay the monolithic cost before probing even one
            // unit. Offer the build's declaration view explicitly when the
            // weaker JS inference merges distinct tuple slots or overloads.
            if diagnostic.as_ref().is_some_and(|d| !d.with_declarations) {
                return Ok(None);
            }
            let roots = program::source_files()
                .into_iter()
                .map(|f| source_file_info(f).file_name.to_string())
                .filter(|f| !is_declaration(f) && Some(f) != dispatch.as_ref())
                .collect();
            let method_demands = crate::trace_phase("frontend member demands", || {
                declarations::member_demands(&source)
            })?;
            let contracts = crate::trace_phase("frontend contract view", || {
                Ok(crate::project::contract_view(options, roots))
            })?;
            let catalog = {
                let _contracts_scope = source_frontend::core::enter_program(Some(contracts));
                crate::trace_phase("frontend contract binding", || {
                    program::bind_all();
                    Ok(())
                })?;
                crate::trace_phase("frontend declaration catalog", || {
                    Ok(Some(declarations::snapshot(
                        &source,
                        console_prelude.clone(),
                        method_demands,
                    )?))
                })?
            };
            source_frontend::program::release_program(contracts);
            Ok(catalog)
        } else {
            Ok(None)
        }
    })?;
    let file = program::source_files()
        .into_iter()
        .find(|node| source_file_info(*node).file_name == source)
        .ok_or_else(|| "JSRN0002: frontend did not return the input source file".to_string())?;
    let project_label = project.map(path_for_frontend);
    program::with_type_checker_for_file(file, move |checker| {
        let opened = crate::trace_phase("frontend reassigned types", || {
            Ok(reassigned_types::open(checker))
        })?;
        let linked = catalog.map(|catalog| catalog.link(checker));
        let mut lowerer = Lowerer::new(checker, source.clone(), console_prelude);
        lowerer.install_reassigned(opened);
        if let Some(linked) = linked {
            lowerer.records = linked.records.into();
            lowerer.unions = linked.unions.into();
            lowerer.callables = linked.callables.into();
            lowerer.declarations = linked.hints.into();
            lowerer.projections = std::sync::Arc::new(linked.projections);
            lowerer.literal_choices = linked.literal_choices.into();
            lowerer.namespace_aliases = linked.namespace_aliases.into();
            lowerer.install_standard_function_facades();
            lowerer.register_referenced_builtin_classes(file);
        }
        let mut plan = crate::trace_phase("frontend module planning", || {
            modules::ModulePlan::link(lowerer.checker, file, diagnostic.is_some())
        })?;
        plan.drop_unevaluated_modules();
        crate::trace_phase("frontend generic specialization planning", || {
            lowerer.plan_generic_specializations(&plan.modules);
            Ok(())
        })?;
        let mut planning_diagnostics = plan.planning_diagnostics.clone();
        lowerer.missing_dynamic_imports = plan.missing_dynamic_imports.clone().into();
        lowerer.unported_lazy_imports = plan.unported_lazy_imports.clone().into();
        lowerer.namespace_values.evaluated_sources = std::sync::Arc::new(
            plan.execution_order
                .iter()
                .map(|module| source_file_info(*module).file_name.to_string())
                .collect(),
        );
        for (index, module) in plan.lazy_modules.iter().enumerate() {
            std::sync::Arc::make_mut(&mut lowerer.lazy_modules).insert(
                source_file_info(*module).file_name.to_string(),
                format!("%lazy_module_{index}"),
            );
        }
        lowerer.unobserved_default_exports =
            modules::unobserved_defaults(lowerer.checker, &plan.modules).into();
        planning_diagnostics.extend(lowerer.inventory_commonjs(&plan, diagnostic.is_some())?);
        for binding in &plan.bindings {
            match binding {
                modules::ImportBinding::Asset {
                    node,
                    path,
                    file,
                    kind,
                } => {
                    lowerer.file = file.clone();
                    if let Err(error) = lowerer.asset_import(*node, path, *kind) {
                        if diagnostic.is_some() {
                            planning_diagnostics.push(error);
                        } else {
                            return Err(error);
                        }
                    }
                }
                modules::ImportBinding::NativeRequire {
                    call,
                    declaration,
                    module,
                    member,
                } => {
                    lowerer
                        .native_require_calls
                        .insert(declarations::Key::of(*call), module);
                    if let Some(member) = member {
                        // `var Buffer = require('buffer').Buffer` binds the
                        // member like `const { Buffer } = require('buffer')`.
                        lowerer
                            .commonjs
                            .native_declarations
                            .insert(declarations::Key::of(*declaration));
                        lowerer.bind_native_member(declaration.name(), module, member);
                    } else if !declaration.is_nil()
                        && declaration.name().kind() == SyntaxKind::ObjectBindingPattern
                    {
                        lowerer
                            .commonjs
                            .native_declarations
                            .insert(declarations::Key::of(*declaration));
                        // Each file's destructured names are its own bindings:
                        // resolving them to the shared module export symbol
                        // would make two modules' `const { x } = require(m)`
                        // assign one global.
                        fn pattern_locals(pattern: Node, names: &mut Vec<Node>) {
                            for element in pattern.elements() {
                                if element.kind() != SyntaxKind::BindingElement {
                                    continue;
                                }
                                match element.name().kind() {
                                    SyntaxKind::Identifier => names.push(element.name()),
                                    SyntaxKind::ObjectBindingPattern => {
                                        pattern_locals(element.name(), names)
                                    }
                                    _ => {}
                                }
                            }
                        }
                        let mut names = Vec::new();
                        pattern_locals(declaration.name(), &mut names);
                        for name in names {
                            let symbol = lowerer.checker.get_symbol_at_location(name, false).0;
                            if symbol != 0 {
                                lowerer.commonjs.local_symbols.insert(symbol);
                            }
                        }
                        lowerer.bind_native_pattern(declaration.name(), module);
                    } else if !declaration.is_nil()
                        && declaration.name().kind() == SyntaxKind::Identifier
                    {
                        let name = declaration.name();
                        let symbol = lowerer.checker.get_symbol_at_location(name, false).0;
                        lowerer.commonjs.local_symbols.insert(symbol);
                        // Conditional var initializers must run at the declaration
                        // site. An alias would expose the module even on the path
                        // where require() never runs.
                        let list = declaration.parent();
                        if !list.flags().intersects(NodeFlags::LET | NodeFlags::CONST)
                            && list.parent().parent().kind() != SyntaxKind::SourceFile
                        {
                            continue;
                        }
                        lowerer
                            .commonjs
                            .native_declarations
                            .insert(declarations::Key::of(*declaration));
                        lowerer.native_namespaces.insert(symbol, module);
                    }
                }
                modules::ImportBinding::CommonJs { .. } => {}
                modules::ImportBinding::Native { node, module, file } => {
                    lowerer.file = file.clone();
                    lowerer.native_import(*node, module);
                }
                modules::ImportBinding::Json { node, path, file } => {
                    lowerer.file = file.clone();
                    if let Err(error) = lowerer.json_import(*node, path) {
                        if diagnostic.is_some() {
                            planning_diagnostics.push(error);
                        } else {
                            return Err(error);
                        }
                    }
                }
            }
        }
        lowerer.plan_replaced_members();
        let linked_diagnostics = diagnostic.as_ref().is_some_and(|options| options.linked);
        if diagnostic.is_none() || linked_diagnostics {
            crate::trace_phase("frontend inventories", || {
                let commonjs_files =
                    crate::trace_phase("frontend CommonJS inventory files", || {
                        Ok(lowerer.commonjs_files())
                    })?;
                crate::trace_phase("frontend implemented interface inventory", || {
                    lowerer.inventory_implemented_interfaces(&plan.modules);
                    Ok(())
                })?;
                crate::trace_phase("frontend value layout planning", || {
                    lowerer.plan_value_layouts(&plan.modules);
                    Ok(())
                })?;
                crate::trace_phase("frontend contextual storage planning", || {
                    lowerer.plan_contextual_record_storage(&plan.modules);
                    Ok(())
                })?;
                crate::trace_phase("frontend declaration inventory", || {
                    lowerer.inventory(&plan.modules);
                    if let Some(path) = &dispatch {
                        lowerer.register_profile(path)?;
                    }
                    Ok(())
                })?;
                crate::trace_phase("frontend enum inventory", || {
                    lowerer.inventory_enums(&plan.modules)
                })?;
                crate::trace_phase("frontend class inventory", || {
                    lowerer.inventory_classes(&plan.modules);
                    Ok(())
                })?;
                // The first ABI pass intentionally precedes class inventory so
                // record/container layouts can be solved without demanding class
                // bodies. Run a monotone nominal pass once class identities exist:
                // emitted JavaScript dependencies can expose `new Class()` as
                // checker `any`, while the AST constructor still proves the
                // concrete owning instance forwarded through private helpers.
                crate::trace_phase("frontend nominal parameter planning", || {
                    lowerer.plan_parameter_abi(&plan.modules);
                    Ok(())
                })?;
                crate::trace_phase("frontend data table inventory", || {
                    lowerer.inventory_data_tables(&plan.modules);
                    Ok(())
                })?;
                crate::trace_phase("frontend module storage inventory", || {
                    lowerer.inventory_storage(&plan.modules);
                    Ok(())
                })?;
                crate::trace_phase("frontend CommonJS storage inventory", || {
                    lowerer.inventory_storage(&commonjs_files);
                    Ok(())
                })?;
                crate::trace_phase("frontend default export inventory", || {
                    lowerer.inventory_default_exports(&plan.modules)
                })?;
                lowerer.install_standard_function_facades();
                Ok(())
            })?;
        }
        let mut body = Vec::new();
        if diagnostic.is_none() {
            body = lowerer.commonjs_prelude();
            body.extend(lowerer.module_link(&plan.modules)?);
            body.extend(lowerer.enum_prelude()?);
            body.extend(lowerer.asset_prelude());
            body.extend(lowerer.hoist_module_vars(&plan.modules)?);
            body.extend(lowerer.hoist_mutable_functions(&plan.modules)?);
        } else {
            // Probes read hoisted module `var`s too. Without their storage,
            // each declaration would report a missing instantiation that a
            // build does not have.
            lowerer.hoist_module_vars(&plan.modules)?;
            lowerer.hoist_mutable_functions(&plan.modules)?;
        }
        if let Some(DiagnosticOptions {
            max_units,
            linked,
            with_declarations,
            start_unit,
            files,
        }) = diagnostic
        {
            let await_sites = plan
                .graph_files
                .iter()
                .map(|file| module_graph::top_level_await_sites(*file))
                .collect::<Vec<_>>();
            let direct = await_sites
                .iter()
                .map(|sites| !sites.is_empty())
                .collect::<Vec<_>>();
            let reaches_await = plan.graph.async_closure(&direct);
            let mut cyclic = vec![false; plan.graph_files.len()];
            for component in plan.graph.components() {
                if component.len() > 1 || plan.graph.edges[component[0]].contains(&component[0]) {
                    for index in component {
                        cyclic[index] = true;
                    }
                }
            }
            let modules_reaching_top_level_await = plan
                .graph_files
                .iter()
                .enumerate()
                .filter(|(index, _)| reaches_await[*index])
                .map(|(index, file)| AsyncModuleDiagnostic {
                    file: source_file_info(*file).file_name.to_string(),
                    has_top_level_await: direct[index],
                    in_static_import_cycle: cyclic[index],
                    await_sites: await_sites[index].clone(),
                })
                .collect();
            let mut candidates = Vec::new();
            let skipped_commonjs_modules = 0;
            // Dynamic targets are not evaluated at entry, but linked
            // diagnostics must still inspect them for independent errors.
            let mut diagnostic_modules = plan.execution_order.clone();
            for module in &plan.graph_files {
                if !diagnostic_modules.contains(module) {
                    diagnostic_modules.push(*module);
                }
            }
            for module in lowerer.commonjs_files() {
                if !diagnostic_modules.contains(&module) {
                    diagnostic_modules.push(module);
                }
            }
            // Filter only the roots of probes. Keep inventories, dependencies
            // and planning diagnostics for the entire project. Page the result
            // in graph order, even if a requested path was supplied twice.
            let mut selected_files = Vec::new();
            if !files.is_empty() {
                diagnostic_modules.retain(|module| {
                    let path = source_file_info(*module).file_name.to_string();
                    if files.contains(&path) {
                        selected_files.push(path);
                        true
                    } else {
                        false
                    }
                });
                if let Some(path) = files.iter().find(|path| !selected_files.contains(path)) {
                    return Err(format!("JSRN0001: --file is not a linked module: {path}"));
                }
            }
            for module in &diagnostic_modules {
                if !linked && *module != file {
                    continue;
                }
                if lowerer.commonjs_index(*module).is_some() {
                    candidates.push((*module, *module));
                    continue;
                }
                for node in module.statements() {
                    if matches!(
                        node.kind(),
                        SyntaxKind::ImportDeclaration | SyntaxKind::ExportDeclaration
                    ) {
                        continue;
                    }
                    candidates.push((*module, node));
                }
            }
            let available_units = candidates.len();
            if start_unit > available_units {
                return Err(format!(
                    "JSRN0001: --start-unit {start_unit} exceeds {available_units} available units"
                ));
            }
            let mut journal = std::env::var_os("JS_RUST_DIAGNOSTIC_JOURNAL")
                .map(|path| {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)
                })
                .transpose()
                .map_err(|e| format!("JSRN0001: diagnostic journal: {e}"))?;
            let mut units = Vec::new();
            for (offset, (module, node)) in candidates
                .into_iter()
                .skip(start_unit)
                .take(max_units)
                .enumerate()
            {
                if std::env::var_os("JS_RUST_TRACE_DIAGNOSTIC_UNITS").is_some() {
                    eprintln!(
                        "js-rust: diagnosing unit {} {:?} at {}:{}..{}",
                        start_unit + offset,
                        node.kind(),
                        source_file_info(module).file_name,
                        node.pos(),
                        node.end()
                    );
                }
                let path = source_file_info(module).file_name.to_string();
                let mut probe = lowerer.diagnostic_fork();
                probe.file = path.clone();
                probe.diagnostic_errors = Some(Vec::new());
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                    || -> Result<(), String> {
                        if node.kind() == SyntaxKind::SourceFile
                            && probe.commonjs_index(node).is_some()
                        {
                            probe.lower_commonjs_selected(Some(node))?;
                        } else if node.kind() == SyntaxKind::FunctionDeclaration {
                            let symbol = if node.name().is_nil() {
                                node.symbol().0
                            } else {
                                probe.symbol(node.name())
                            };
                            probe.request_function(symbol, node, functions::UseKind::Value)?;
                        } else {
                            probe.statement(node)?;
                        }
                        loop {
                            let result = if let Some(index) = probe.classes.next() {
                                let restore = probe.diagnostic_checkpoint();
                                match probe.lower_constructor(index) {
                                    Ok(_) => Ok(()),
                                    Err(error) => {
                                        restore(&mut probe);
                                        Err(error)
                                    }
                                }
                            } else if let Some(signature) = probe.classes.next_method() {
                                let restore = probe.diagnostic_checkpoint();
                                match probe.lower_function(signature) {
                                    Ok(_) => Ok(()),
                                    Err(error) => {
                                        restore(&mut probe);
                                        Err(error)
                                    }
                                }
                            } else if let Some((symbol, signature)) = probe.functions.next() {
                                let restore = probe.diagnostic_checkpoint();
                                let result = match probe.lower_function(signature) {
                                    Ok(_) => Ok(()),
                                    Err(error) => {
                                        restore(&mut probe);
                                        Err(probe.functions.explain(symbol, error))
                                    }
                                };
                                probe.functions.finish(symbol);
                                result
                            } else {
                                break;
                            };
                            if let Err(error) = result {
                                probe.diagnostic_errors.as_mut().unwrap().push(error);
                            }
                        }
                        Ok(())
                    },
                ))
                .unwrap_or_else(|payload| {
                    let detail = payload
                        .downcast_ref::<&str>()
                        .copied()
                        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                        .unwrap_or("non-string checker panic");
                    Err(format!(
                        "JSRN9001: isolated lowering probe panicked: {detail}"
                    ))
                });
                let mut diagnostics = probe.diagnostic_errors.take().unwrap_or_default();
                if let Err(error) = result {
                    diagnostics.push(error);
                }
                diagnostics.dedup();
                units.push(DiagnosticUnit {
                    file: path,
                    start: node.pos(),
                    end: node.end(),
                    kind: format!("{:?}", node.kind()),
                    diagnostic: diagnostics.first().cloned(),
                    diagnostics,
                });
                if let Some(journal) = &mut journal {
                    use std::io::Write;
                    serde_json::to_writer(&mut *journal, units.last().unwrap())
                        .map_err(|e| e.to_string())?;
                    writeln!(journal).map_err(|e| e.to_string())?;
                    journal.flush().map_err(|e| e.to_string())?;
                }
            }
            let mut diagnostic_groups = std::collections::BTreeMap::<String, Vec<usize>>::new();
            for (index, unit) in units.iter().enumerate() {
                for error in &unit.diagnostics {
                    if let Some(first) = error.lines().next() {
                        let entries = diagnostic_groups.entry(first.into()).or_default();
                        let index = start_unit + index;
                        if !entries.contains(&index) {
                            entries.push(index);
                        }
                    }
                }
            }

            return Ok(Outcome::Diagnostics(Diagnostics {
                kind: "isolated-lowering-diagnostics",
                schema_version: 1,
                compiler: "rust",
                engine: "none",
                frontend_revision: super::REVISION,
                entry: source.clone(),
                project: project_label,
                scope: if linked {
                    "Diagnostic-only statement recovery rolls back failed lowering mutations and continues at the next statement; later errors may be secondary to missing bindings. Independent statement and function probes share the checked project and build-grade global layout inventories, but prior initializers are not executed. Uncalled functions are included. Semantic TypeScript errors and recoverable module-planning failures are reported but do not stop probes. Isolated checker panics become unit diagnostics, so failures may still reflect missing initializer state or generic inference; success is not a valid IR, Rust, or executable certificate. CommonJS module initializers are probed in their own module context; uncalled CommonJS exports may remain undemanded. Normal build remains authoritative."
                } else {
                    "Diagnostic-only statement recovery rolls back failed lowering mutations and continues at the next statement; later errors may be secondary to missing bindings. Independent statement and function probes share the checked project but not lowering state; prior initializers are not executed. Uncalled functions are included. Semantic TypeScript errors and recoverable module-planning failures are reported but do not stop probes. Dependency declaration catalogs and global layout inventories are skipped, and isolated checker panics become unit diagnostics, so failures may reflect missing ABI hints, prerequisites or generic inference; success is not a valid IR, Rust, or executable certificate. CommonJS module initializers are probed in their own module context; uncalled CommonJS exports may remain undemanded. Normal build remains authoritative."
                },
                selected_files,
                analyzed_units: units.len(),
                available_units,
                start_unit,
                skipped_commonjs_modules,
                truncated: start_unit.saturating_add(units.len()) < available_units,
                declaration_catalog_skipped: execution.is_some() && !with_declarations,
                global_inventories_skipped: !linked,
                typescript_diagnostics,
                planning_diagnostics,
                diagnostic_groups,
                modules_reaching_top_level_await,
                source_modules: plan.source_modules(),
                units,
            }));
        }
        let entry_candidate = file
            .statements()
            .into_iter()
            .last()
            .is_some_and(|statement| {
                if statement.kind() != SyntaxKind::ExpressionStatement {
                    return false;
                }
                let call = primitives::primitive_source(statement.expression());
                if call.kind() == SyntaxKind::AwaitExpression {
                    return true;
                }
                if call.kind() != SyntaxKind::CallExpression
                    || !lowerer.process_member(call.expression(), "exit")
                {
                    return false;
                }
                let args = call.arguments().into_iter().collect::<Vec<_>>();
                args.len() == 1
                    && primitives::primitive_source(args[0]).kind() == SyntaxKind::AwaitExpression
            });
        // Direct await statements and for-await loops can share the entry's
        // continuation. Exclude nested suspensions, await using and async imports.
        let direct_await = |statement: Node| {
            statement.kind() == SyntaxKind::ExpressionStatement
                && statement.expression().kind() == SyntaxKind::AwaitExpression
        };
        let direct_for_await = |statement: Node| {
            statement.kind() == SyntaxKind::ForOfStatement && !statement.await_modifier().is_nil()
        };
        let direct_awaits = file
            .statements()
            .into_iter()
            .filter(|statement| direct_await(*statement) || direct_for_await(*statement))
            .count();
        let all_direct =
            direct_awaits > 0 && direct_awaits == module_graph::top_level_await_sites(file).len();
        let only_entry_suspends = (entry_candidate || all_direct)
            && plan.graph_files.iter().all(|module| {
                *module == file || module_graph::top_level_await_sites(*module).is_empty()
            });
        let mut async_entry = false;
        for module in &plan.execution_order {
            lowerer.file = source_file_info(*module).file_name.to_string();
            if std::env::var_os("JS_RUST_TRACE_FUNCTIONS").is_some() {
                eprintln!(
                    "js-rust: lowering module {} (+{} ms)",
                    lowerer.file,
                    crate::trace_elapsed_ms()
                );
            }
            if let Some(index) = lowerer.commonjs_index(*module) {
                body.push(Stmt::Expression {
                    expr: lowerer.commonjs_call(index, *module),
                    loc: lowerer.loc(*module),
                });
                body.extend(lowerer.commonjs_snapshots(index, *module));
            } else {
                let statements = module.statements().into_iter().collect::<Vec<_>>();
                let terminal = statements.last().copied().filter(|statement| {
                    if *module != file
                        || !only_entry_suspends
                        || statement.kind() != SyntaxKind::ExpressionStatement
                    {
                        return false;
                    }
                    let call = primitives::primitive_source(statement.expression());
                    if call.kind() == SyntaxKind::AwaitExpression {
                        return module_graph::top_level_await_sites(*module).len() == 1;
                    }
                    if call.kind() != SyntaxKind::CallExpression
                        || !lowerer.process_member(call.expression(), "exit")
                    {
                        return false;
                    }
                    let args = call.arguments().into_iter().collect::<Vec<_>>();
                    args.len() == 1
                        && primitives::primitive_source(args[0]).kind()
                            == SyntaxKind::AwaitExpression
                        && module_graph::top_level_await_sites(*module).len() == 1
                });
                for statement in statements
                    .iter()
                    .take(statements.len() - usize::from(terminal.is_some()))
                {
                    if *module == file && only_entry_suspends && all_direct {
                        if direct_await(*statement) {
                            body.push(Stmt::Expression {
                                expr: lowerer
                                    .terminal_await(statement.expression(), &Type::Void)?,
                                loc: lowerer.loc(*statement),
                            });
                            async_entry = true;
                            continue;
                        }
                        if direct_for_await(*statement) {
                            lowerer.is_async_function = true;
                            body.extend(lowerer.statement(*statement)?);
                            lowerer.is_async_function = false;
                            async_entry = true;
                            continue;
                        }
                    }
                    body.extend(lowerer.statement(*statement)?);
                }
                if let Some(statement) = terminal {
                    let call = primitives::primitive_source(statement.expression());
                    let direct = call.kind() == SyntaxKind::AwaitExpression;
                    let await_node = if direct {
                        call
                    } else {
                        primitives::primitive_source(call.arguments().into_iter().next().unwrap())
                    };
                    let terminal_type = if direct {
                        // A top-level await expression discards its fulfilled
                        // value. Keep the Await as a terminal return so the
                        // continuation emitter can resume and complete the
                        // async entry without inventing a typed local.
                        Type::Void
                    } else {
                        Type::F64
                    };
                    let awaited = lowerer.terminal_await(await_node, &terminal_type)?;
                    if !direct {
                        lowerer.ensure_exception_classes(call)?;
                    }
                    if direct {
                        body.push(Stmt::Return {
                            value: Some(awaited),
                            loc: lowerer.loc(await_node),
                        });
                    } else {
                        let local = lowerer.construction_local(terminal_type, false);
                        body.push(Stmt::VarDecl {
                            local_id: local.id.clone(),
                            init: awaited,
                            loc: lowerer.loc(await_node),
                        });
                        body.push(Stmt::Expression {
                            expr: Expr::LibCall {
                                r#fn: "process.exit".into(),
                                args: vec![lowerer.construction_read(&local, await_node)],
                                r#type: Type::Void,
                                loc: lowerer.loc(call),
                            },
                            loc: lowerer.loc(statement),
                        });
                    }
                    if !direct {
                        body.push(Stmt::Return {
                            value: None,
                            loc: lowerer.loc(statement),
                        });
                    }
                    async_entry = true;
                }
            }
        }
        let mut functions = vec![Function {
            is_async: async_entry,
            generator: None,
            adopts: None,
            rest: false,
            name: "__main".into(),
            params: vec![],
            captures: None,
            return_type: Type::Void,
            locals: std::mem::take(&mut lowerer.locals),
            body,
            loc: Loc {
                file: source.clone(),
                start: 0,
                end: file.end(),
            },
        }];
        let trace_lazy = std::env::var_os("JS_RUST_TRACE_FUNCTIONS").is_some();
        for (position, module) in plan.lazy_modules.iter().enumerate() {
            lowerer.file = source_file_info(*module).file_name.to_string();
            if trace_lazy {
                eprintln!(
                    "js-rust: lowering lazy module {}/{} {} (+{} ms)",
                    position + 1,
                    plan.lazy_modules.len(),
                    lowerer.file,
                    crate::trace_elapsed_ms()
                );
            }
            lowerer.locals.clear();
            lowerer.bindings.clear();
            lowerer.var_defined.clear();
            let mut body = Vec::new();
            let index = plan
                .graph_files
                .iter()
                .position(|file| file == module)
                .expect("linked lazy module");
            for dependency in &plan.graph.edges[index] {
                let target = plan.graph_files[*dependency];
                let path = source_file_info(target).file_name.to_string();
                if let Some(name) = lowerer.lazy_modules.get(&path) {
                    body.push(Stmt::Expression {
                        expr: Expr::Call {
                            callee: name.clone(),
                            args: vec![],
                            r#type: Type::Void,
                            loc: lowerer.loc(*module),
                        },
                        loc: lowerer.loc(*module),
                    });
                } else if let Some(index) = lowerer.commonjs_file_index(&path) {
                    body.push(Stmt::Expression {
                        expr: lowerer.commonjs_call(index, *module),
                        loc: lowerer.loc(*module),
                    });
                    body.extend(lowerer.commonjs_snapshots(index, *module));
                }
            }
            for statement in module.statements() {
                body.extend(lowerer.statement(statement)?);
            }
            functions.push(Function {
                is_async: false,
                generator: None,
                adopts: None,
                rest: false,
                name: lowerer.lazy_modules[&lowerer.file].clone(),
                params: vec![],
                captures: None,
                return_type: Type::Void,
                locals: std::mem::take(&mut lowerer.locals),
                body,
                loc: lowerer.loc(*module),
            });
        }
        functions.extend(crate::trace_phase("frontend CommonJS lowering", || {
            lowerer.lower_commonjs()
        })?);
        let mut dynamic_receivers_scanned = 0;
        let mut skipped_dynamic_methods = HashSet::<(usize, String)>::new();
        let mut demanded_dynamic_methods = HashSet::new();
        let mut boxed_setters = std::collections::BTreeMap::new();
        // A class can be boxed in one pass and a method name first invoked in
        // a later one, so these sets grow over the whole worklist.
        let mut invoked_methods = std::collections::BTreeSet::new();
        let mut boxed_classes = std::collections::BTreeSet::new();
        let mut computed_receivers = std::collections::BTreeSet::new();
        let mut computed_values = std::collections::BTreeSet::new();
        let mut literals = std::collections::BTreeSet::new();
        let mut erased_computed_read = false;
        loop {
            for (interface, names) in lowerer.classes.take_deferred_interface_methods() {
                for (_, class) in lowerer.classes.source_class_candidates() {
                    if !matches!(
                        class.kind(),
                        SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
                    ) || class.name().is_nil()
                    {
                        continue;
                    }
                    let symbol = lowerer.checker.get_symbol_at_location(class.name(), false);
                    if symbol.0 == 0 {
                        continue;
                    }
                    let instance = lowerer.checker.get_declared_type_of_symbol(symbol);
                    if !lowerer.checker.is_type_assignable_to(instance, interface) {
                        continue;
                    }
                    let Some(index) = lowerer.classes.definition_index_for_node(class) else {
                        continue;
                    };
                    for name in &names {
                        if let Some((owner, method)) = lowerer.classes.method_candidate(index, name)
                        {
                            lowerer.request_method(owner, name, method)?;
                        }
                    }
                }
            }
            for (declaration, name) in lowerer.classes.take_deferred_erased_methods() {
                if let Some(owner) = lowerer
                    .classes
                    .definition_index_for_node(declaration.parent())
                {
                    lowerer.request_method(owner, &name, declaration)?;
                }
            }
            if let Some(index) = lowerer.classes.next() {
                if std::env::var_os("JS_RUST_TRACE_FUNCTIONS").is_some() {
                    eprintln!("js-rust: lowering constructor {index}");
                }
                functions.push(lowerer.lower_constructor(index)?);
                functions.extend(lowerer.agent_method_functions(index));
                continue;
            }
            if let Some(signature) = lowerer.classes.next_method() {
                if std::env::var_os("JS_RUST_TRACE_FUNCTIONS").is_some() {
                    eprintln!(
                        "js-rust: lowering method {} at {}:{}..{}",
                        signature.name,
                        signature.file,
                        signature.node.pos(),
                        signature.node.end()
                    );
                }
                // An extracted method answers `name`, `length` and `toString`.
                if signature.node.kind() == SyntaxKind::MethodDeclaration
                    && let Some(metadata) = super::function_properties::metadata(signature.node)
                {
                    lowerer
                        .function_names
                        .entry(signature.name.clone())
                        .or_insert(metadata);
                }
                functions.push(lowerer.lower_function(signature)?);
                continue;
            }
            let Some((symbol, signature)) = lowerer.functions.next() else {
                // Erasing a class-typed receiver into a dynamic invocation
                // still dispatches to that class's prototype methods. Demand
                // their erased implementations so the dispatcher has a slot.
                let mut erased_receivers = Vec::new();
                let unions = &lowerer.unions;
                let records = &lowerer.records;
                let classes = &lowerer.classes;
                let mut collect = |value: &Expr| {
                    if let Expr::DynInvoke { recv, method, .. } = value {
                        invoked_methods.insert(method.clone());
                        if let Expr::DynFrom { value: source, .. } = recv.as_ref() {
                            erased_receivers.push((source.ty(), method.clone()));
                        }
                    }
                    if let Expr::LibCall { r#fn, args, .. } = value
                        && r#fn == "dyn.invokeSpread"
                        && let [recv, Expr::StrLit { value: method, .. }, _] = args.as_slice()
                    {
                        invoked_methods.insert(method.clone());
                        if let Expr::DynFrom { value: source, .. } = recv {
                            erased_receivers.push((source.ty(), method.clone()));
                        }
                    }
                    // `[...erased.keys()]` consumes the iterator in place.
                    if let Expr::LibCall { r#fn, args, .. } = value
                        && r#fn == "dyn.mapKeysImmediate"
                    {
                        invoked_methods.insert("keys".to_string());
                        if let [Expr::DynFrom { value: source, .. }] = args.as_slice() {
                            erased_receivers.push((source.ty(), "keys".to_string()));
                        }
                    }
                    // `super[key]()` reaches the methods of the base class,
                    // which the class itself may override.
                    if let Expr::LibCall { r#fn, args, .. } = value
                        && r#fn == "class.superMember"
                        && let [home, key, _] = args.as_slice()
                        && let Type::Classval { class_name } = home.ty()
                        && let Some(base) = classes.base_name(&class_name)
                    {
                        if let Expr::StrLit { value: name, .. } = key {
                            erased_receivers
                                .push((Type::Object { class_name: base }, name.clone()));
                        } else {
                            computed_receivers.insert(base);
                        }
                    }
                    // `erased.get(key)` extracts the method value first.
                    if let Expr::DynKeyGet {
                        value: receiver,
                        key,
                        ..
                    } = value
                    {
                        if let Expr::StrLit { value: name, .. } = key.as_ref() {
                            invoked_methods.insert(name.clone());
                        } else if let Expr::DynFrom { value: source, .. } = receiver.as_ref() {
                            // `this[command](...)` can name any member.
                            match source.ty() {
                                Type::Object { class_name } => {
                                    computed_receivers.insert(class_name)
                                }
                                Type::Classval { class_name } => computed_values.insert(class_name),
                                _ => false,
                            };
                        } else {
                            erased_computed_read = true;
                        }
                    }
                    if let Expr::StrLit { value: text, .. } = value
                        && text.len() <= 64
                    {
                        literals.insert(text.clone());
                    }
                    // A class instance boxed anywhere (for example stored in
                    // an interface-typed field) can later receive any
                    // dynamically invoked method name. So can the instances
                    // of an erased class value, which may be constructed
                    // dynamically (`new registry.Socket(...)`). A hoisted
                    // `var` holds either one in a union with undefined.
                    if let Expr::DynFrom { value: source, .. } = value {
                        boxed_class_names(&source.ty(), unions, records, &mut boxed_classes);
                    }
                };
                for function in &functions[dynamic_receivers_scanned..] {
                    function.visit_expressions(&mut collect);
                }
                for function in &lowerer.lifted.0.0 {
                    function.visit_expressions(&mut collect);
                }
                dynamic_receivers_scanned = functions.len();
                // A boxed instance can be converted to a primitive or
                // serialized without any call naming the method.
                if !boxed_classes.is_empty() {
                    for name in ["toString", "valueOf", "toJSON"] {
                        invoked_methods.insert(name.to_string());
                    }
                }
                // A native stream calls the overridden methods of its object.
                if lowerer.classes.has_streams() {
                    for class in [
                        classes::node_streams::READABLE,
                        classes::node_streams::WRITABLE,
                    ] {
                        boxed_classes.insert(class.to_string());
                    }
                    for name in classes::node_streams::HOOKS {
                        invoked_methods.insert(name.to_string());
                    }
                }
                // `dispatch(target, "start")` reads `target[name]` from an
                // untyped receiver: the name is a literal somewhere else.
                if erased_computed_read {
                    invoked_methods.append(&mut literals);
                }
                let mut requested = false;
                for (owner, declaration, method) in lowerer.classes.erased_member_demand(
                    classes::ErasedMember::Method,
                    &boxed_classes,
                    &invoked_methods,
                    &computed_receivers,
                ) {
                    if demanded_dynamic_methods.insert((owner, method.clone()))
                        && lowerer
                            .request_dynamic_method(owner, &method, declaration)
                            .is_ok()
                    {
                        requested = true;
                    }
                }
                for (source, method) in erased_receivers {
                    for declaration in lowerer.classes.dynamic_method_candidates_for_type(
                        &source,
                        &method,
                        &lowerer.unions,
                    ) {
                        let Some(owner) = lowerer
                            .classes
                            .definition_index_for_node(declaration.parent())
                        else {
                            continue;
                        };
                        if demanded_dynamic_methods.insert((owner, method.clone()))
                            && lowerer
                                .request_dynamic_method(owner, &method, declaration)
                                .is_ok()
                        {
                            requested = true;
                        }
                    }
                }
                // Dynamic reads of a getter on a boxed instance (for example
                // `cache.size` through an interface field) need the getter.
                for class_name in &boxed_classes {
                    if let Some(index) = lowerer.classes.definition_index_for_name(class_name) {
                        lowerer.classes.collect_setters(index, &mut boxed_setters);
                    }
                }
                lowerer.classes.collect_agent_setters(&mut boxed_setters);
                for (owner, getter, name) in lowerer.classes.erased_member_demand(
                    classes::ErasedMember::Getter,
                    &boxed_classes,
                    &invoked_methods,
                    &computed_receivers,
                ) {
                    if demanded_dynamic_methods.insert((owner, format!("get:{name}")))
                        && lowerer
                            .request_accessor(owner, &name, false, getter)
                            .is_ok()
                    {
                        requested = true;
                    }
                }
                // `registry[name].create()` reaches a static method through
                // an untyped class value.
                for (owner, member, name) in lowerer.classes.erased_member_demand(
                    classes::ErasedMember::Static,
                    &boxed_classes,
                    &invoked_methods,
                    &computed_values,
                ) {
                    if demanded_dynamic_methods.insert((owner, format!("static:{name}")))
                        && lowerer.request_static_value(owner, &name, member).is_ok()
                    {
                        requested = true;
                    }
                }
                let writes = lowerer.classes.dynamic_writes.clone();
                for (owner, member, name) in lowerer.classes.erased_member_demand(
                    classes::ErasedMember::StaticSetter,
                    &boxed_classes,
                    &writes,
                    &computed_values,
                ) {
                    if demanded_dynamic_methods.insert((owner, format!("static set:{name}")))
                        && lowerer.request_static_value(owner, &name, member).is_ok()
                    {
                        requested = true;
                    }
                }
                // A dynamic write and the boxed receiver can be discovered
                // in different passes. Demand a setter even if no statically
                // typed assignment referenced its body.
                for ((owner, name), &setter) in &boxed_setters {
                    if lowerer.classes.dynamic_writes.contains(name)
                        && demanded_dynamic_methods.insert((*owner, format!("set:{name}")))
                        && lowerer.request_accessor(*owner, name, true, setter).is_ok()
                    {
                        requested = true;
                    }
                }
                if requested {
                    continue;
                }
                let pending = lowerer
                    .classes
                    .missing_dynamic_method_specializations()
                    .into_iter()
                    .filter(|(owner, name, _)| {
                        !skipped_dynamic_methods.contains(&(*owner, name.clone()))
                    })
                    .collect::<Vec<_>>();
                if pending.is_empty() {
                    break;
                }
                for (owner, name, node) in pending {
                    // A same-named candidate without an erased form stays out of
                    // the dynamic table (see dynamic_method_candidates_for_type);
                    // remember it so this worklist terminates.
                    if let Err(error) = lowerer.request_dynamic_method(owner, &name, node) {
                        if !error.contains("erased generator, super, private, capturing or dynamically created prototype methods are not ported") {
                            return Err(error);
                        }
                        skipped_dynamic_methods.insert((owner, name));
                    }
                }
                continue;
            };
            if std::env::var_os("JS_RUST_TRACE_FUNCTIONS").is_some() {
                eprintln!(
                    "js-rust: lowering function {} at {}:{}..{}",
                    signature.name,
                    signature.file,
                    signature.node.pos(),
                    signature.node.end()
                );
            }
            if let Some(metadata) = super::function_properties::metadata(signature.node) {
                lowerer
                    .function_names
                    .insert(signature.name.clone(), metadata);
            }
            let function = lowerer
                .lower_function(signature)
                .map_err(|error| lowerer.functions.explain(symbol, error))?;
            lowerer.functions.finish(symbol);
            functions.push(function);
        }
        crate::trace_phase("frontend dynamic constructors", || {
            lowerer.populate_dynamic_constructors()
        })?;
        crate::trace_phase("frontend namespace type linking", || {
            lowerer.link_namespace_layouts(&functions, file);
            Ok(())
        })?;
        functions[0].body.splice(0..0, lowerer.namespace_prelude());
        let boxed_prelude = lowerer.boxed_prelude();
        functions[0].body.splice(0..0, boxed_prelude);
        let console_prelude = lowerer.console_global_prelude();
        functions[0].body.splice(0..0, console_prelude);
        let private_prelude = lowerer
            .deferred_private_slots
            .iter()
            .map(|(id, ty)| Stmt::Assign {
                local_id: id.clone(),
                initializes_global: true,
                value: Expr::New {
                    class_name: super::weak_maps::CLASS.into(),
                    args: vec![],
                    r#type: ty.clone(),
                    loc: functions[0].loc.clone(),
                },
                loc: functions[0].loc.clone(),
            })
            .collect::<Vec<_>>();
        functions[0].body.splice(0..0, private_prelude);
        functions.extend(lowerer.lifted.take());
        // A module global published by several CommonJS modules (each
        // `const { X } = require(m)` of the same export) is initialized to
        // undefined before any module runs; every publisher then re-assigns,
        // whatever order the requires execute in.
        // `const { runtimeFeatures } = require('./runtime-features.js')` in
        // undici resolves to the exporting module's own `const instance`,
        // which already initialized that cell when the require ran; the
        // destructuring publisher then re-assigns the same export value.
        {
            let mut seen = HashSet::new();
            let mut demoted = HashSet::new();
            for function in functions.iter_mut() {
                for stmt in function.body.iter_mut() {
                    if let Stmt::Assign {
                        local_id,
                        initializes_global: initializes @ true,
                        ..
                    } = stmt
                        && !seen.insert(local_id.clone())
                        && lowerer.published_module_globals.contains(local_id.as_str())
                    {
                        *initializes = false;
                        demoted.insert(local_id.clone());
                    }
                }
            }
            for global in lowerer
                .globals
                .iter_mut()
                .filter(|global| demoted.contains(&global.id))
            {
                global.mutable = true;
            }
        }
        if !lowerer.shared_module_globals.is_empty() {
            fn reassign(body: &mut [Stmt], shared: &HashSet<String>) {
                for stmt in body {
                    match stmt {
                        Stmt::Assign {
                            local_id,
                            initializes_global,
                            ..
                        } if shared.contains(local_id.as_str()) => *initializes_global = false,
                        Stmt::Block { body, .. } => reassign(body, shared),
                        _ => {}
                    }
                }
            }
            let shared = lowerer.shared_module_globals.clone();
            for function in functions.iter_mut() {
                reassign(&mut function.body, &shared);
            }
            let mut ids = shared.into_inner().into_iter().collect::<Vec<_>>();
            ids.sort();
            let loc = functions[0].loc.clone();
            let prelude = ids
                .into_iter()
                .map(|local_id| Stmt::Assign {
                    local_id,
                    initializes_global: true,
                    value: Expr::DynFrom {
                        value: Box::new(Expr::UnitLit {
                            unit: "undefined",
                            r#type: Type::Undefined,
                            loc: loc.clone(),
                        }),
                        r#type: Type::Dyn,
                        loc: loc.clone(),
                    },
                    loc: loc.clone(),
                })
                .collect::<Vec<_>>();
            functions[0].body.splice(0..0, prelude);
        }
        // A later demand can widen a queued private function's parameter to
        // Dyn after an earlier caller has already been lowered. Reconcile the
        // resulting direct calls against the final signature before linking
        // runtime types. Boxing preserves the original container owner and
        // evaluates the argument exactly once; descriptor-sensitive values
        // remain refused by the ordinary erasure boundary.
        reconcile_dynamic_call_arguments(&mut functions, |actual| {
            !matches!(actual, Type::Record { shape_id } if lowerer.callables.contains_key(shape_id))
                && !(matches!(actual, Type::Union { .. }) && lowerer.native_type_contains(actual, |ty| {
                    matches!(ty, Type::Record { shape_id } if lowerer.callables.contains_key(shape_id))
                }))
                && lowerer.dynamic_erasure_reason(actual).is_none()
        });
        reconcile_closure_signatures(&mut functions, |actual| {
            !matches!(actual, Type::Record { shape_id } if lowerer.callables.contains_key(shape_id))
                && lowerer.dynamic_erasure_reason(actual).is_none()
        });
        crate::trace_phase("frontend call receiver validation", || {
            lowerer.validate_call_receivers(&functions)
        })?;
        crate::trace_phase("frontend runtime type linking", || {
            lowerer.link_runtime_types(&functions, file)
        })?;
        crate::trace_phase("frontend class layout finalization", || {
            lowerer.finalize_class_layouts()
        })?;
        let source_modules = plan.source_modules();
        Ok(Outcome::Module(Module {
            lookup: Default::default(),
            ir_version: ir::VERSION,
            source_file: source.clone(),
            source_modules,
            entry: "__main".into(),
            functions,
            records: lowerer.records.into_inner(),
            unions: lowerer.unions.into_inner(),
            globals: lowerer.globals.into_inner(),
            function_names: lowerer.function_names.into_inner(),
            classes: lowerer
                .classes
                .into_inner()
                .layouts
                .into_inner()
                .into_classes()
                .chain(lowerer.namespace_values.into_inner().layouts)
                .collect(),
        }))
    })
}

// The pinned checker pads an empty initializer with optional properties
// before assigning a contextual method signature. It can report TS7031
// during padding even when the final binding has the exact property type.
// Require both sides of that contract, including the resolved binding.
/// Classes whose instances a boxed value exposes: the value itself, or the
/// members of a boxed array, set, map or record.
fn boxed_class_names(
    ty: &Type,
    unions: &[ir::Union],
    records: &[ir::Record],
    names: &mut std::collections::BTreeSet<String>,
) {
    let mut pending = vec![ty];
    let mut seen_unions = std::collections::HashSet::new();
    let mut seen_records = std::collections::HashSet::new();
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Object { class_name } | Type::Classval { class_name } => {
                names.insert(class_name.clone());
            }
            Type::Array { elem } | Type::Set { elem } => pending.push(elem),
            Type::Map { value, .. } => pending.push(value),
            Type::Union { union_id } if seen_unions.insert(*union_id) => {
                pending.extend(unions[*union_id].arms.iter());
            }
            Type::Record { shape_id } if seen_records.insert(*shape_id) => {
                pending.extend(records[*shape_id].fields.iter().map(|field| &field.r#type));
            }
            _ => {}
        }
    }
}

fn contextually_typed_default(diagnostic: &source_frontend::core::Diagnostic) -> bool {
    if diagnostic.code != 7031 || diagnostic.file.is_nil() {
        return false;
    }
    fn binding_at(node: Node, pos: i32) -> Option<Node> {
        if pos < node.pos() || pos >= node.end() {
            return None;
        }
        if node.kind() == SyntaxKind::BindingElement {
            return Some(node);
        }
        let mut found = None;
        node.for_each_child(&mut |child: Node| {
            found = binding_at(child, pos);
            found.is_some()
        });
        found
    }
    let Some(binding) = binding_at(diagnostic.file, diagnostic.pos) else {
        return false;
    };
    let pattern = binding.parent();
    let parameter = pattern.parent();
    if binding.name().kind() != SyntaxKind::Identifier
        || !binding.property_name().is_nil()
        || !binding.initializer().is_nil()
        || !binding.dot_dot_dot_token().is_nil()
        || get_token_pos_of_node(binding.name(), diagnostic.file, false) != diagnostic.pos
        || binding.name().end() != diagnostic.end
        || pattern.kind() != SyntaxKind::ObjectBindingPattern
        || parameter.kind() != SyntaxKind::Parameter
        || !parameter.type_().is_nil()
        || parameter.initializer().is_nil()
        || parameter.initializer().kind() != SyntaxKind::ObjectLiteralExpression
        || !parameter.initializer().properties().is_empty()
        || parameter.parent().kind() != SyntaxKind::MethodDeclaration
        || parameter.parent().parent().kind() != SyntaxKind::ObjectLiteralExpression
    {
        return false;
    }
    program::with_type_checker_for_file(diagnostic.file, move |checker| {
        let context = checker.get_contextually_typed_parameter_type(parameter);
        if context.is_nil() {
            return false;
        }
        let properties = checker.get_properties_of_type(context).to_vec();
        let Some(property) = properties.into_iter().find(|&property| {
            let symbol = checker.sym(property);
            symbol.flags.intersects(SymbolFlags::OPTIONAL)
                && symbol.name.as_ref() == binding.name().text()
        }) else {
            return false;
        };
        let actual = checker.get_type_at_location(binding.name());
        actual.is_some()
            && !checker
                .ty(actual)
                .flags
                .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN)
            && actual == checker.get_type_of_symbol(property)
    })
}

pub(super) fn check_program(allow_semantic_errors: bool) -> Result<Vec<String>, String> {
    // Configuration, syntax and global-environment errors can invalidate the
    // AST/checker contract itself, so they remain fatal in every mode.
    let mut blocking = program::get_config_file_parsing_diagnostics();
    blocking.extend(program::get_program_diagnostics());
    blocking.extend(program::get_syntactic_diagnostics(Node::NIL));
    blocking.extend(program::get_global_diagnostics());
    if !blocking.is_empty() {
        return Err(blocking
            .iter()
            .map(program::format_diagnostic)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    // Semantic diagnostics still leave a usable checked tree. Normal builds
    // reject them, while diagnose records all of them and continues isolated
    // lowering so one consumer type error cannot hide compiler coverage gaps.
    let semantic = crate::incremental::semantics::diagnostics(allow_semantic_errors)
        .iter()
        .filter(|diagnostic| !contextually_typed_default(diagnostic))
        .map(program::format_diagnostic)
        .collect::<Vec<_>>();
    if !allow_semantic_errors && !semantic.is_empty() {
        return Err(semantic.join("\n"));
    }
    Ok(semantic)
}

#[cfg(test)]
mod dynamic_call_reconciliation_tests {
    use super::*;

    fn loc() -> Loc {
        Loc {
            file: "late-abi.ts".into(),
            start: 0,
            end: 1,
        }
    }

    fn function(name: &str, params: Vec<Param>, body: Vec<Stmt>) -> Function {
        Function {
            is_async: false,
            generator: None,
            adopts: None,
            rest: false,
            name: name.into(),
            params,
            captures: None,
            return_type: Type::Void,
            locals: vec![],
            body,
            loc: loc(),
        }
    }

    fn call(callee: &str, value: Expr) -> Expr {
        Expr::Call {
            callee: callee.into(),
            args: vec![value],
            r#type: Type::Void,
            loc: loc(),
        }
    }

    fn variable(name: &str, ty: Type) -> Expr {
        Expr::VarRef {
            local_id: name.into(),
            r#type: ty,
            loc: loc(),
        }
    }

    #[test]
    fn reconciles_nested_calls_once_and_keeps_erasure_fences() {
        let bytes = Type::Bytes { elem: "u8".into() };
        let array = Type::Array {
            elem: Box::new(Type::String),
        };
        let record = Type::Record { shape_id: 1 };
        let blocked = Type::Record { shape_id: 7 };
        let param = |ty| Param {
            local_id: "p".into(),
            name: "p".into(),
            r#type: ty,
        };
        let nested = Expr::Sequence {
            stmts: vec![Stmt::Expression {
                expr: call("dynamic", variable("array", array.clone())),
                loc: loc(),
            }],
            result: Box::new(call("dynamic", variable("record", record))),
            r#type: Type::Void,
            loc: loc(),
        };
        let caller = function(
            "caller",
            vec![],
            vec![Stmt::If {
                cond: Expr::BoolLit {
                    value: true,
                    r#type: Type::Bool,
                    loc: loc(),
                },
                then: vec![
                    Stmt::Expression {
                        expr: call("dynamic", variable("bytes", bytes)),
                        loc: loc(),
                    },
                    Stmt::Expression {
                        expr: call("dynamic", variable("optional", Type::Union { union_id: 1 })),
                        loc: loc(),
                    },
                    Stmt::Expression {
                        expr: nested,
                        loc: loc(),
                    },
                ],
                else_: Some(vec![
                    Stmt::Expression {
                        expr: call("dynamic", variable("blocked", blocked)),
                        loc: loc(),
                    },
                    Stmt::Expression {
                        expr: call("fixed", variable("array", array.clone())),
                        loc: loc(),
                    },
                ]),
                loc: loc(),
            }],
        );
        let mut functions = vec![
            function("dynamic", vec![param(Type::Dyn)], vec![]),
            function("fixed", vec![param(array)], vec![]),
            caller,
        ];
        let can_erase = |ty: &Type| !matches!(ty, Type::Record { shape_id: 7 });
        assert_eq!(
            reconcile_dynamic_call_arguments(&mut functions, can_erase),
            4
        );
        assert_eq!(
            reconcile_dynamic_call_arguments(&mut functions, can_erase),
            0
        );
        let mut boxed = 0;
        let mut blocked_or_fixed = 0;
        functions[2].visit_expressions(&mut |expression| {
            if let Expr::Call { callee, args, .. } = expression {
                if matches!(args.first(), Some(Expr::DynFrom { .. })) {
                    boxed += 1;
                }
                if (callee == "fixed"
                    || matches!(
                        args.first().map(Expr::ty),
                        Some(Type::Record { shape_id: 7 })
                    ))
                    && !matches!(args.first(), Some(Expr::DynFrom { .. }))
                {
                    blocked_or_fixed += 1;
                }
            }
        });
        assert_eq!(boxed, 4);
        assert_eq!(blocked_or_fixed, 2);
    }

    #[test]
    fn widened_closure_targets_keep_their_published_abi_through_an_adapter() {
        let param = |ty| Param {
            local_id: "p".into(),
            name: "p".into(),
            r#type: ty,
        };
        let published = Type::Func {
            params: vec![Type::String],
            ret: Box::new(Type::Void),
            rest: false,
        };
        let closure = Expr::Closure {
            fn_name: "late".into(),
            captures: vec![],
            r#type: published.clone(),
            loc: loc(),
        };
        let user = function(
            "user",
            vec![],
            vec![
                Stmt::Expression {
                    expr: closure.clone(),
                    loc: loc(),
                },
                Stmt::Expression {
                    expr: closure,
                    loc: loc(),
                },
            ],
        );
        let mut functions = vec![function("late", vec![param(Type::Dyn)], vec![]), user];
        assert_eq!(reconcile_closure_signatures(&mut functions, |_| true), 2);
        assert_eq!(
            functions.len(),
            3,
            "one adapter per target and published ABI"
        );
        let adapter = &functions[2];
        assert_eq!(adapter.params[0].r#type, Type::String);
        assert!(
            matches!(&adapter.body[0], Stmt::Expression { expr: Expr::Call { callee, args, .. }, .. }
            if callee == "late" && matches!(args.as_slice(), [Expr::DynFrom { .. }]))
        );
        let mut targets = Vec::new();
        functions[1].visit_expressions(&mut |expression| {
            if let Expr::Closure {
                fn_name, r#type, ..
            } = expression
            {
                targets.push((fn_name.clone(), r#type.clone()));
            }
        });
        assert_eq!(
            targets,
            vec![
                (adapter.name.clone(), published.clone()),
                (adapter.name.clone(), published)
            ]
        );
        assert_eq!(reconcile_closure_signatures(&mut functions, |_| true), 0);
    }
}
