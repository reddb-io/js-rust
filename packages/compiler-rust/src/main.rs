#![forbid(unsafe_code)]

mod builtins;
mod crates;
mod emit;
mod frontend;
mod incremental;
mod ir;
mod project;
mod rewrite;
mod string_builtins;
mod survey;

use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

fn main() -> ExitCode {
    let worker = std::thread::Builder::new()
        .name("js-rust-frontend".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(run)
        .expect("js-rust: cannot start frontend worker");
    worker
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn run() -> ExitCode {
    match execute() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn execute() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let command = args
        .next()
        .ok_or("usage: js-rust build <file> [--output bin|library.rs|directory] [--project <tsconfig>]; js-rust build <file> [--release | --compact] [--pack] [--crate-bytes N] [--env-default NAME=VALUE] [--function-profile file.json] [--out <binary>]; js-rust build <file> --emit ir|rust|chunks|chunk-abi --out <path>; js-rust inspect|diagnose <file> --out <report.json>; js-rust survey <manifest.json> --out <report.json>; js-rust builtins")?;
    // Private producer for a staged crate build. Only the parent can run
    // Cargo and publish a binary to the requested destination.
    let producer = command == "__stage-crates";
    let command = if producer { "build".into() } else { command };
    if command == "survey" {
        return survey::run(args);
    }
    if command == "builtins" {
        if args.next().is_some() {
            return Err("JSRN0001: builtins takes no arguments".into());
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&builtins::manifest()).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if command == "--version" {
        println!(
            "js-rust native 0.1.1-rust.0; frontend {}; IR {}; engine none",
            frontend::REVISION,
            ir::VERSION
        );
        return Ok(());
    }
    if command != "build" && command != "inspect" && command != "diagnose" {
        return Err("JSRN0001: expected build, inspect, diagnose, survey or builtins".into());
    }
    let input = fs::canonicalize(PathBuf::from(
        args.next().ok_or("JSRN0001: missing input file")?,
    ))
    .map_err(|e| format!("JSRN0001: input: {e}"))?;
    if !matches!(
        input.extension().and_then(|e| e.to_str()),
        Some("ts" | "js" | "mts" | "mjs" | "cjs")
    ) {
        return Err("JSRN0001: expected a TypeScript/JavaScript file".into());
    }
    let mut kind = String::from("bin");
    let mut out = None;
    let mut output = None;
    let mut explicit_emit = false;
    let mut project_path = None;
    let mut max_units = 100usize;
    let mut start_unit = 0usize;
    let mut linked = false;
    let mut with_declarations = false;
    let mut diagnostic_files = Vec::new();
    let mut release = false;
    let mut compact = false;
    let mut pack = false;
    let mut allow_semantic_errors = false;
    let mut chunk_bytes = 4 * 1024 * 1024usize;
    let mut explicit_chunks = false;
    let mut crate_bytes = None;
    let mut function_profile = None;
    let mut env_defaults = std::collections::BTreeMap::new();
    while let Some(arg) = args.next() {
        if arg == "--emit" {
            explicit_emit = true;
            if command != "build" {
                return Err("JSRN0001: --emit is only for build".into());
            }
            kind = args
                .next()
                .ok_or("JSRN0001: missing --emit value")?
                .into_string()
                .map_err(|_| "JSRN0001: invalid --emit")?;
        } else if arg == "--project" {
            project_path = Some(PathBuf::from(
                args.next().ok_or("JSRN0001: missing --project value")?,
            ));
        } else if arg == "--output" && command == "build" {
            if output.is_some() {
                return Err("JSRN0001: duplicate --output".into());
            }
            let value = args
                .next()
                .filter(|s| !s.is_empty() && !s.to_string_lossy().starts_with("--"))
                .ok_or("JSRN0001: missing --output value")?;
            output = Some(PathBuf::from(value));
        } else if arg == "--out" {
            out = Some(PathBuf::from(
                args.next().ok_or("JSRN0001: missing --out value")?,
            ));
        } else if arg == "--function-profile" && command == "build" {
            if function_profile.is_some() {
                return Err("JSRN0001: duplicate --function-profile".into());
            }
            function_profile = Some(PathBuf::from(
                args.next()
                    .ok_or("JSRN0001: missing --function-profile file")?,
            ));
        } else if arg == "--env-default" && command == "build" {
            let spec = args
                .next()
                .and_then(|s| s.into_string().ok())
                .ok_or("JSRN0001: --env-default expects NAME=VALUE")?;
            let (key, value) = spec
                .split_once('=')
                .ok_or("JSRN0001: --env-default expects NAME=VALUE")?;
            if key.is_empty()
                || !key.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                })
            {
                return Err("JSRN0001: invalid environment variable name".into());
            }
            if env_defaults.keys().any(|k: &String| {
                if cfg!(windows) {
                    k.eq_ignore_ascii_case(key)
                } else {
                    k == key
                }
            }) {
                return Err(format!("JSRN0001: duplicate environment default for {key}"));
            }
            env_defaults.insert(key.to_owned(), value.to_owned());
        } else if arg == "--crate-bytes" && command == "build" {
            crate_bytes = Some(
                args.next()
                    .and_then(|arg| arg.to_str()?.parse::<usize>().ok())
                    .filter(|size| *size > 0)
                    .ok_or("JSRN0001: --crate-bytes expects a positive integer")?,
            );
        } else if arg == "--chunk-bytes" && command == "build" {
            explicit_chunks = true;
            chunk_bytes = args
                .next()
                .and_then(|arg| arg.to_str().and_then(|value| value.parse().ok()))
                .filter(|value| *value > 0)
                .ok_or("JSRN0001: --chunk-bytes expects a positive integer")?;
        } else if arg == "--compact" && command == "build" {
            compact = true;
            release = true;
        } else if arg == "--pack" && command == "build" {
            pack = true;
        } else if arg == "--release" && command == "build" {
            release = true;
        } else if arg == "--allow-semantic-errors" && command == "build" {
            allow_semantic_errors = true;
        } else if arg == "--planning-only" && command == "diagnose" {
            max_units = 0;
        } else if arg == "--max-units" && command == "diagnose" {
            max_units = args
                .next()
                .and_then(|arg| arg.to_str().and_then(|s| s.parse().ok()))
                .filter(|n| *n <= 10000)
                .ok_or("JSRN0001: --max-units expects an integer from 0 to 10000")?;
        } else if arg == "--all" && command == "diagnose" {
            max_units = usize::MAX;
        } else if arg == "--linked" && command == "diagnose" {
            linked = true;
        } else if arg == "--with-declarations" && command == "diagnose" {
            with_declarations = true;
            linked = true;
        } else if arg == "--file" && command == "diagnose" {
            let path = args.next().ok_or("JSRN0001: missing --file value")?;
            let file = fs::canonicalize(path).map_err(|e| format!("JSRN0001: --file: {e}"))?;
            diagnostic_files.push(frontend::path_for_frontend(&file));
            linked = true;
        } else if arg == "--start-unit" && command == "diagnose" {
            start_unit = args
                .next()
                .and_then(|arg| arg.to_str().and_then(|s| s.parse().ok()))
                .ok_or("JSRN0001: --start-unit expects a nonnegative integer")?;
        } else if arg != "--no-engine" {
            return Err(format!("JSRN0001: unsupported option {arg:?}"));
        }
    }
    if !matches!(
        kind.as_str(),
        "bin" | "ir" | "rust" | "chunks" | "chunk-abi"
    ) {
        return Err("JSRN0001: --emit expects bin, ir, rust, chunks or chunk-abi".into());
    }
    if compact {
        crate_bytes.get_or_insert(2_300_000);
    }
    if pack && kind != "bin" {
        return Err("JSRN0001: --pack requires binary emission".into());
    }
    if release && kind != "bin" {
        return Err("JSRN0001: --release requires binary emission".into());
    }
    if !env_defaults.is_empty() && !matches!(kind.as_str(), "bin" | "rust") {
        return Err("JSRN0001: --env-default requires binary or Rust emission".into());
    }
    if producer && crate_bytes.is_none() {
        return Err("JSRN0001: missing crate budget".into());
    }
    if crate_bytes.is_some() && kind != "bin" {
        return Err("JSRN0001: --crate-bytes requires binary emission".into());
    }
    if output.is_some() && explicit_emit {
        return Err("JSRN0001: choose --output or --emit with --out".into());
    }
    if let Some(destination) = output.filter(|p| p.as_os_str() != "bin") {
        if out.is_some()
            || pack
            || crate_bytes.is_some()
            || explicit_chunks
            || release
            || allow_semantic_errors
            || function_profile.is_some()
            || !env_defaults.is_empty()
            || producer
        {
            return Err(
                "JSRN0001: Rust rewrite requires checked sources and no binary or --out options"
                    .into(),
            );
        }
        return rewrite::run(&input, project_path.as_deref(), destination);
    }
    let binary_only = command == "build" && kind == "bin" && out.is_none();
    let out = match out {
        Some(out) => out,
        None if command == "build" && kind == "bin" && !producer => {
            let mut name = input
                .file_stem()
                .ok_or("JSRN0001: invalid entry name")?
                .to_owned();
            name.push(std::env::consts::EXE_SUFFIX);
            PathBuf::from(name)
        }
        None => return Err("JSRN0001: --out is required".into()),
    };
    let out = if out.is_absolute() {
        out
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(out)
    };
    if fs::canonicalize(&out).is_ok_and(|path| path == input) {
        return Err("JSRN0001: output would overwrite the input".into());
    }
    if binary_only {
        check_implicit_binary(&out)?;
    }
    if !binary_only
        && command == "build"
        && kind == "bin"
        && (out.with_extension("rs") == out || out.with_extension("ir.json") == out)
    {
        return Err("JSRN0001: binary output collides with an IR/Rust sidecar".into());
    }
    if cfg!(windows)
        && command == "build"
        && kind == "bin"
        && !out
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("JSRN0001: Windows binary output must end in .exe".into());
    }
    let parent = out.parent().ok_or("JSRN0001: output has no parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let work = tempfile::Builder::new()
        .prefix("js-rust-native-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let project = project::discover(&input, project_path.as_deref())?;
    if command == "diagnose" {
        if out.extension().and_then(|ext| ext.to_str()) != Some("json") {
            return Err("JSRN0001: diagnose output must be a .json report".into());
        }
        if out.exists() {
            let old = fs::read(&out)
                .ok()
                .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok());
            if !old.is_some_and(|value| {
                value["kind"] == "isolated-lowering-diagnostics" && value["schemaVersion"] == 1
            }) {
                return Err(
                    "JSRN0001: diagnose only replaces an existing diagnostic report".into(),
                );
            }
        }
        let report = frontend::diagnose(
            &input,
            work.path(),
            project.as_deref(),
            frontend::DiagnosticOptions {
                max_units,
                linked,
                with_declarations,
                start_unit,
                files: diagnostic_files,
            },
        )?;
        atomic_write(
            &out,
            &serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
        )?;
        println!(
            "{}",
            serde_json::json!({"diagnostics": out, "compiler": "rust", "engine": "none"})
        );
        return Ok(());
    }
    if command == "inspect" {
        if kind != "bin" {
            return Err(
                "JSRN0001: inspect writes a JSON inventory; --emit is only for build".into(),
            );
        }
        let report = frontend::inspect::inspect(&input, work.path(), project.as_deref())?;
        atomic_write(
            &out,
            &serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
        )?;
        println!(
            "{}",
            serde_json::json!({"inspection": out, "engine": "none", "compiler": "rust"})
        );
        return Ok(());
    }
    if kind == "chunks" {
        // Chunking is an architectural diagnostic as well as an emission
        // step. It must remain available when later statement lowering has
        // unsupported surfaces, otherwise large projects regress to the
        // first-error-at-a-time workflow this plan is intended to replace.
        let diagnostics = trace_phase("frontend module planning", || {
            frontend::diagnose(&input, work.path(), project.as_deref(), Default::default())
        })?;
        let plan = trace_phase("chunk planning", || {
            emit::chunks::plan_sources(&diagnostics.source_modules, chunk_bytes)
                .map_err(|e| format!("JSRN9001: {e}"))
        })?;
        atomic_write(
            &out,
            &serde_json::to_vec_pretty(&plan).map_err(|e| e.to_string())?,
        )?;
        println!(
            "{}",
            serde_json::json!({
                "compiler": "rust",
                "engine": "none",
                "chunkPlanPath": out,
                "chunks": plan.chunks.len(),
                "targetWeight": plan.target_weight,
                "totalWeight": plan.total_weight
            })
        );
        return Ok(());
    }
    let report = |(ir_path, rust_path, binary_path): Artifacts| {
        println!(
            "{}",
            serde_json::json!({ "compiler": "rust", "backend": "rust", "engine": "none", "externalFfi": false,
        "frontendRevision": frontend::REVISION, "irVersion": ir::VERSION,
        "project": project, "profile": if release { "release" } else { "dev" },
        "irPath": ir_path, "rustPath": rust_path, "binaryPath": binary_path,
        "compact": compact, "packed": pack,
        "semanticDiagnosticsAccepted": allow_semantic_errors })
        );
    };
    if let Some(limit) = crate_bytes.filter(|_| !producer) {
        // Keep unpublished sidecars on the destination volume. When the
        // producer exits the OS reclaims the whole frontend heap before
        // partitioning and rustc, even with a non-trimming allocator.
        let scratch = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
        let base = scratch.path().join("stage.exe");
        let summary = crates::Stage::translate(&base)?;
        let ir = tempfile::TempPath::try_from_path(base.with_extension("ir.json"))
            .map_err(|e| e.to_string())?;
        let rs = tempfile::TempPath::try_from_path(base.with_extension("rs"))
            .map_err(|e| e.to_string())?;
        let source = fs::read_to_string(&rs).map_err(|e| e.to_string())?;
        let binary = trace_phase("Cargo", || {
            crates::compile(
                source,
                summary.ranges,
                &input,
                work.path(),
                summary.uses_runtime,
                release,
                limit,
                compact,
            )
        })?;
        report(publish_binary(&out, &binary, ir, rs, binary_only, pack)?);
        return Ok(());
    }
    // Physical Rust modules need the complete chunk plan. Their diagnostic
    // layout remains uncached. A crate budget only affects the later split.
    let physical =
        !producer && std::env::var("JS_RUST_NATIVE_RUST_MODULES").is_ok_and(|v| v == "1");
    // A permissive build must report its semantic diagnostics on every run.
    // A profile is a separate source input outside the ordinary cache key.
    let mut cache = if function_profile.is_none()
        && !physical
        && !allow_semantic_errors
        && matches!(kind.as_str(), "bin" | "rust")
    {
        incremental::Cache::open(
            incremental::Settings {
                entry: &input,
                rust_only: kind == "rust",
                project: project.as_deref(),
                chunks: producer.then_some(chunk_bytes),
                defaults: &env_defaults,
            },
            work.path(),
            producer.then_some(parent),
        )
    } else {
        None
    };
    let publish = |translation: incremental::Translation| -> Result<(), String> {
        let incremental::Translation { ir, rust, stage } = translation;
        if producer {
            ir.expect("crate producer sidecar")
                .persist(out.with_extension("ir.json"))
                .map_err(|e| e.to_string())?;
            rust.persist(out.with_extension("rs"))
                .map_err(|e| e.to_string())?;
            serde_json::to_writer(std::io::stdout().lock(), &stage).map_err(|e| e.to_string())?;
        } else if kind == "rust" {
            rust.persist(&out).map_err(|e| e.to_string())?;
            report((None, Some(out.clone()), None));
        } else {
            let source = fs::read_to_string(rust.path()).map_err(|e| e.to_string())?;
            let binary = trace_phase("Cargo", || {
                compile(source, None, work.path(), stage.uses_runtime, release)
            })?;
            report(publish_binary(
                &out,
                &binary,
                ir.expect("binary sidecar").into_temp_path(),
                rust.into_temp_path(),
                binary_only,
                pack,
            )?);
        }
        Ok(())
    };
    if let Some(translation) = cache.as_mut().and_then(|c| c.hit(parent, kind == "rust")) {
        drop(cache);
        return publish(translation);
    }
    let module = trace_phase("frontend", || {
        frontend::lower_with_profile(
            &input,
            work.path(),
            project.as_deref(),
            allow_semantic_errors,
            function_profile.as_deref(),
        )
    })?;
    if let Some(path) = std::env::var_os("JS_RUST_TRACE_FRONTEND_IR") {
        let json = serde_json::to_vec_pretty(&module).map_err(|error| error.to_string())?;
        std::fs::write(path, json).map_err(|error| error.to_string())?;
    }
    trace_phase("IR validation", || {
        ir::validate(&module).map_err(|e| format!("JSRN9001: {e}"))
    })?;
    if kind == "chunk-abi" {
        let emission = trace_phase("measured Rust emission", || {
            emit::rust_with_metrics(&module).map_err(|e| format!("JSRN9001: {e}"))
        })?;
        let total_bytes = emission.source.len();
        let function_body_bytes = emission.function_body_bytes.values().sum();
        let section_bytes = emission.section_bytes.clone();
        let adapter_definitions = emission.adapter_definitions;
        let retained_adapters = emission.retained_adapters;
        let removed_adapter_bytes = emission.removed_adapter_bytes;
        let mut plan = trace_phase("chunk ABI planning", || {
            emit::chunks::plan_abi(&module, chunk_bytes).map_err(|e| format!("JSRN9001: {e}"))
        })?;
        plan.measured_rust = Some(emit::chunks::MeasuredRust {
            total_bytes,
            abi_and_root_bytes: emission.abi_and_root_bytes,
            function_body_bytes,
            by_source_module: emission.function_body_bytes,
            by_section: emission.section_bytes,
            value_adapter_definitions: adapter_definitions,
            retained_value_adapters: retained_adapters,
            removed_value_adapter_bytes: removed_adapter_bytes,
            removed_dead_locals: emission.removed_dead_locals,
            removed_dead_local_declarations: emission.removed_dead_local_declarations,
            removed_dead_local_assignments: emission.removed_dead_local_assignments,
            preserved_dead_local_effects: emission.preserved_dead_local_effects,
            callable_functions: emission.callable_functions,
            direct_only_functions: emission.direct_only_functions,
            function_abi_types: emission.function_abi_types,
        });
        atomic_write(
            &out,
            &serde_json::to_vec_pretty(&plan).map_err(|e| e.to_string())?,
        )?;
        println!(
            "{}",
            serde_json::json!({
                "compiler": "rust",
                "engine": "none",
                "chunkAbiPath": out,
                "chunks": plan.chunks.len(),
                "crossChunkReferences": plan.cross_chunk_references.len(),
                "abiOwnedFunctions": plan.abi_owned_functions.len(),
                "abiOwnedClasses": plan.abi_owned_classes.len(),
                "abiOwnedGlobals": plan.abi_owned_globals.len()
                ,"measuredRustBytes": total_bytes
                ,"measuredAbiAndRootBytes": plan.measured_rust.as_ref().unwrap().abi_and_root_bytes
                ,"measuredFunctionBodyBytes": function_body_bytes
                ,"measuredSectionBytes": section_bytes
                ,"valueAdapterDefinitions": adapter_definitions
                ,"retainedValueAdapters": retained_adapters
                ,"removedValueAdapterBytes": removed_adapter_bytes
                ,"removedDeadLocals": emission.removed_dead_locals
                ,"removedDeadLocalDeclarations": emission.removed_dead_local_declarations
                ,"removedDeadLocalAssignments": emission.removed_dead_local_assignments
                ,"preservedDeadLocalEffects": emission.preserved_dead_local_effects
                ,"callableFunctions": emission.callable_functions
                ,"directOnlyFunctions": emission.direct_only_functions
                ,"functionAbiTypes": emission.function_abi_types
            })
        );
        return Ok(());
    }
    let stage_ir = || trace_phase("IR serialization", || stage_json(parent, &module));
    let emit_rust = |module, bodies: Option<&mut incremental::Bodies>| {
        trace_phase("Rust emission", || {
            emit::rust_with_env_defaults(module, &env_defaults, bodies)
                .map_err(|e| format!("JSRN9001: {e}"))
        })
    };
    if kind == "ir" {
        stage_ir()?.persist(&out).map_err(|e| e.to_string())?;
        report((Some(out.clone()), None, None));
        return Ok(());
    }
    if kind == "rust" && cache.is_none() {
        atomic_write(&out, emit_rust(module, None)?.source.as_bytes())?;
        report((None, Some(out.clone()), None));
        return Ok(());
    }
    let ir = (kind != "rust").then(stage_ir).transpose()?;
    if physical {
        let plan = emit::chunks::plan_abi(&module, chunk_bytes)
            .map_err(|e| format!("JSRN9001: {e}"))?
            .partition;
        let uses_runtime = emit::uses_runtime(&module);
        let rust = emit_rust(module, None)?;
        let file = stage_bytes(parent, rust.source.as_bytes())?;
        let binary = trace_phase("Cargo", || {
            compile(
                rust.source,
                Some((plan, rust.function_ranges)),
                work.path(),
                uses_runtime,
                release,
            )
        })?;
        report(publish_binary(
            &out,
            &binary,
            ir.expect("physical binary sidecar").into_temp_path(),
            file.into_temp_path(),
            binary_only,
            pack,
        )?);
        return Ok(());
    }
    let generate = |module: ir::Module, bodies: Option<&mut incremental::Bodies>| {
        let plan = if producer {
            Some(
                emit::chunks::plan_abi(&module, chunk_bytes)
                    .map_err(|e| format!("JSRN9001: {e}"))?
                    .partition,
            )
        } else {
            None
        };
        let uses_runtime = emit::uses_runtime(&module);
        let rust = emit_rust(module, bodies)?;
        let stage = match plan {
            Some(plan) => crates::Stage::new(&rust, &plan, uses_runtime)?,
            None => crates::Stage {
                ranges: Vec::new(),
                uses_runtime,
            },
        };
        Ok((stage_bytes(parent, rust.source.as_bytes())?, stage))
    };
    let translation = match cache {
        Some(cache) => cache.after_analysis(module, ir, parent, work.path(), generate)?,
        None => {
            let (rust, stage) = generate(module, None)?;
            incremental::Translation { ir, rust, stage }
        }
    };
    publish(translation)
}

fn native_target() -> PathBuf {
    std::env::var_os("JS_RUST_NATIVE_CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/native-programs"))
}

type Artifacts = (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>);

// The implicit destination may already be a source file (especially on
// platforms with no executable suffix). Require an explicit --out there.
fn check_implicit_binary(out: &Path) -> Result<(), String> {
    use std::io::{ErrorKind, Read};
    let metadata = match fs::symlink_metadata(out) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("JSRN0001: {}: {e}", out.display())),
        Ok(m) => m,
    };
    let mut header = [0; 4];
    if metadata.is_file()
        && fs::File::open(out)
            .and_then(|mut f| f.read_exact(&mut header))
            .is_ok()
        && (header.starts_with(b"MZ")
            || &header == b"\x7fELF"
            || matches!(u32::from_le_bytes(header), 0xfeedfacf | 0xfeedface))
    {
        return Ok(());
    }
    Err(format!(
        "JSRN0001: refusing to overwrite {} by default, choose --out explicitly",
        out.display()
    ))
}

fn publish_binary(
    out: &Path,
    binary: &Path,
    ir_file: tempfile::TempPath,
    rust_file: tempfile::TempPath,
    binary_only: bool,
    pack: bool,
) -> Result<Artifacts, String> {
    let parent = out.parent().ok_or("output has no parent")?;
    let ir_path = out.with_extension("ir.json");
    let rust_path = out.with_extension("rs");
    let staged = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    if pack {
        trace_phase("pack", || pack_binary(binary, staged.path(), parent))?;
    } else {
        fs::copy(binary, staged.path()).map_err(|e| e.to_string())?;
    }
    if binary_only {
        check_implicit_binary(out)?;
        staged.persist(out).map_err(|e| e.to_string())?;
        return Ok((None, None, Some(out.into())));
    }
    ir_file.persist(&ir_path).map_err(|e| e.to_string())?;
    rust_file.persist(&rust_path).map_err(|e| e.to_string())?;
    staged.persist(out).map_err(|e| e.to_string())?;
    Ok((Some(ir_path), Some(rust_path), Some(out.into())))
}

// Pack a private output. Cargo cache entries, previous executables and source
// sidecars must survive a failed packer or a failed integrity check.
fn pack_binary(binary: &Path, staged: &Path, parent: &Path) -> Result<(), String> {
    let dir = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
    let packed = dir.path().join(if cfg!(windows) {
        "packed.exe"
    } else {
        "packed"
    });
    let tool = std::env::var_os("JS_RUST_UPX")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "upx".into());
    for test in [false, true] {
        let mut command = Command::new(&tool);
        command.env_remove("UPX");
        if test {
            command.arg("-t").arg(&packed);
        } else {
            command.args(["-6", "-o"]).arg(&packed).arg(binary);
        }
        let result = command
            .output()
            .map_err(|e| format!("JSRN0003: --pack requires UPX on PATH or JS_RUST_UPX: {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "JSRN0003: UPX {} failed ({}): {}{}",
                if test {
                    "integrity check"
                } else {
                    "compression"
                },
                result.status,
                String::from_utf8_lossy(&result.stderr),
                String::from_utf8_lossy(&result.stdout)
            ));
        }
    }
    fs::copy(packed, staged).map_err(|e| e.to_string())?;
    Ok(())
}

/// Milliseconds since the first trace query in this process.
fn trace_elapsed_ms() -> u128 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis()
}

fn trace_phase<T>(name: &str, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if !std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|value| value == "1") {
        return work();
    }
    eprintln!("js-rust: {name} started");
    let start = std::time::Instant::now();
    let result = work();
    eprintln!(
        "js-rust: {name} {} ({} ms)",
        if result.is_ok() { "finished" } else { "failed" },
        start.elapsed().as_millis()
    );
    result
}

// Large programs can have hundreds of MiB of pretty-printed IR. Stream it
// to an unpublished file so it never overlaps rustc's working set in RAM.
fn stage_json(
    parent: &Path,
    value: &impl serde::Serialize,
) -> Result<tempfile::NamedTempFile, String> {
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    {
        let mut writer = BufWriter::new(&mut file);
        serde_json::to_writer_pretty(&mut writer, value).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
    }
    Ok(file)
}

fn stage_bytes(parent: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile, String> {
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let file = stage_bytes(path.parent().ok_or("output has no parent")?, bytes)?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

// A compiler launched by cargo test/run inherits metadata for its parent
// package. Cargo supplies these values afresh to each child build script.
// Letting the outer values leak into fingerprint checks invalidates shared
// dependencies when switching between a shell and a Cargo-launched driver.
fn application_cargo() -> Command {
    let mut command = Command::new(cargo_executable());
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("CARGO_PKG_")
            || name.starts_with("CARGO_CFG_")
            || matches!(
                name.as_str(),
                "CARGO_MANIFEST_DIR"
                    | "CARGO_MANIFEST_PATH"
                    | "CARGO_MANIFEST_LINKS"
                    | "CARGO_CRATE_NAME"
                    | "CARGO_BIN_NAME"
                    | "OUT_DIR"
            )
        {
            command.env_remove(key);
        }
    }
    command
}

fn cargo_executable() -> PathBuf {
    for variable in ["JS_RUST_CARGO", "CARGO"] {
        if let Some(value) = std::env::var_os(variable).filter(|value| !value.is_empty()) {
            return PathBuf::from(value);
        }
    }
    if cfg!(windows) {
        if let Some(path) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path) {
                let candidate = directory.join("cargo.exe");
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let candidate = PathBuf::from(profile).join(".cargo/bin/cargo.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("cargo")
}

struct RustSourceModule {
    name: String,
    source: String,
}

fn split_rust_source(
    source: &str,
    ranges: &[emit::RustFunctionRange],
    partition: &emit::chunks::ChunkPlan,
) -> Result<(String, Vec<RustSourceModule>), String> {
    if ranges.is_empty() {
        return Ok((source.into(), Vec::new()));
    }
    for pair in ranges.windows(2) {
        if pair[0].end != pair[1].start {
            return Err("JSRN9001: emitted function ranges are not contiguous".into());
        }
    }
    let mut owner = std::collections::BTreeMap::<&str, &str>::new();
    for chunk in &partition.chunks {
        for module in &chunk.modules {
            owner.insert(module, &chunk.id);
        }
    }
    let mut groups = std::collections::BTreeMap::<String, Vec<&emit::RustFunctionRange>>::new();
    for range in ranges {
        groups
            .entry(
                owner
                    .get(range.source_file.as_str())
                    .copied()
                    .unwrap_or("js_rust_abi")
                    .into(),
            )
            .or_default()
            .push(range);
    }
    let mut declarations = String::new();
    let mut modules = Vec::with_capacity(groups.len());
    for (index, (_, ranges)) in groups.into_iter().enumerate() {
        let name = format!("js_rust_functions_{index:04}");
        declarations.push_str(&format!("mod {name};\npub(crate) use {name}::*;\n"));
        let body_bytes: usize = ranges.iter().map(|range| range.end - range.start).sum();
        let mut module_source = String::with_capacity("use super::*;\n".len() + body_bytes);
        module_source.push_str("use super::*;\n");
        for range in ranges {
            let function = &source[range.start..range.end];
            let function = function
                .strip_prefix("\nfn ")
                .ok_or("JSRN9001: emitted function does not start at its Rust item boundary")?;
            module_source.push_str("\npub(crate) fn ");
            module_source.push_str(function);
        }
        modules.push(RustSourceModule {
            name,
            source: module_source,
        });
    }
    let first = ranges.first().unwrap().start;
    let last = ranges.last().unwrap().end;
    let mut root = String::with_capacity(source.len() - (last - first) + declarations.len());
    root.push_str(&source[..first]);
    root.push_str(&declarations);
    root.push_str(&source[last..]);
    Ok((root, modules))
}

fn compile(
    source: String,
    partition: Option<(emit::chunks::ChunkPlan, Vec<emit::RustFunctionRange>)>,
    work: &Path,
    uses_runtime: bool,
    release: bool,
) -> Result<PathBuf, String> {
    fs::create_dir(work.join("src")).map_err(|e| e.to_string())?;
    let sqlite = source.contains("runtime::sqlite_");
    let main = work.join("src/main.rs");
    let modules = if let Some((plan, ranges)) = partition {
        let (root, modules) = split_rust_source(&source, &ranges, &plan)?;
        fs::write(main, root).map_err(|e| e.to_string())?;
        modules
    } else {
        fs::write(main, &source).map_err(|e| e.to_string())?;
        Vec::new()
    };
    drop(source);
    let module_count = modules.len();
    for module in modules {
        fs::write(
            work.join("src").join(format!("{}.rs", module.name)),
            &module.source,
        )
        .map_err(|e| e.to_string())?;
    }
    if std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|value| value == "1") {
        eprintln!(
            "js-rust: Cargo source uses {} generated function module(s)",
            module_count
        );
    }
    // Unique package names let parallel builds share dependency artifacts
    // without racing over the program binary after Cargo releases its lock.
    let package = work
        .file_name()
        .ok_or("missing work directory name")?
        .to_string_lossy()
        .replace('-', "_");
    let compiler_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let runtime_root = compiler_root.join("../runtime-rust");
    let quote_path = |path: &Path| {
        serde_json::to_string(&frontend::path_for_frontend(path)).map_err(|e| e.to_string())
    };
    let mut manifest = format!(
        "[package]\nname = {package:?}\nversion = \"0.0.0\"\nedition = \"2024\"\n[dependencies]\nryu-js = \"=1.0.2\"\n"
    );
    if uses_runtime {
        let runtime = fs::canonicalize(&runtime_root).map_err(|e| e.to_string())?;
        let features = if sqlite {
            ", features = [\"sqlite\"]"
        } else {
            ""
        };
        manifest.push_str(&format!("reddb-io-js-rust-runtime = {{ path = {}, default-features = false{features} }}\n[patch.crates-io]\nzlib-rs = {{path = {}}}\nurl = {{path = {}}}\n", quote_path(&runtime)?, quote_path(&runtime.join("vendor/zlib-rs"))?, quote_path(&runtime.join("vendor/url"))?));
        fs::copy(runtime.join("Cargo.lock"), work.join("Cargo.lock")).map_err(|e| e.to_string())?;
    }
    manifest.push_str("[profile.dev]\ndebug = 0\nincremental = false\n[profile.release]\ndebug = 0\nincremental = false\nopt-level = 3\n");
    fs::write(work.join("Cargo.toml"), manifest).map_err(|e| e.to_string())?;
    let target = crate::native_target();
    // The only executable used by the compiler is the Rust build toolchain.
    // Offline dependencies are preloaded by the documented Cargo fetch step.
    let mut command = application_cargo();
    command
        .current_dir(work)
        .args([
            "rustc",
            "--offline",
            "--quiet",
            "--jobs",
            "1",
            "--manifest-path",
        ])
        .arg(work.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .arg("--bin")
        .arg(&package)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_BUILD_JOBS", "1");
    if release {
        command.arg("--release");
    }
    // Generated programs intentionally contain many compatibility helpers and
    // mechanically named symbols. Asking rustc to lint those adds tens of
    // thousands of diagnostics and significant peak memory on large graphs.
    // Keep generated applications inside a predictable memory envelope. A
    // single LLVM unit retains the entire generated graph until the end; the
    // red-dev acceptance crate exceeded 20 GiB that way. Sixteen units, still
    // under Cargo's one-worker jobserver, release backend state incrementally
    // and completed the same crate below an 18 GiB observed peak. Builders can
    // override the partition count for a different memory/size tradeoff.
    let codegen_units = std::env::var("JS_RUST_NATIVE_CODEGEN_UNITS")
        .ok()
        .filter(|value| value.parse::<usize>().is_ok_and(|units| units > 0))
        .unwrap_or_else(|| "16".to_owned());
    let codegen_units_flag = format!("codegen-units={codegen_units}");
    command.args([
        "--",
        "-A",
        "warnings",
        "-C",
        codegen_units_flag.as_str(),
        "-C",
        crates::strip_option(),
    ]);
    if cfg!(all(windows, target_env = "msvc")) {
        command.args(["-C", "link-arg=/STACK:16777216"]);
    }
    let output = command
        .output()
        .map_err(|e| format!("JSRN0003: cannot start Cargo: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "JSRN0003: Rust compilation failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let name = if cfg!(windows) {
        format!("{package}.exe")
    } else {
        package
    };
    let binary = work.join(if cfg!(windows) {
        "program.exe"
    } else {
        "program"
    });
    fs::copy(
        target
            .join(if release { "release" } else { "debug" })
            .join(name),
        &binary,
    )
    .map_err(|e| e.to_string())?;
    Ok(binary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_sidecar_preserves_pretty_json_and_publishes_only_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ir.json");
        fs::write(&path, "old").unwrap();
        let value = serde_json::json!({"modules": ["a", "β"], "body": "abc".repeat(8192)});
        let staged = stage_json(dir.path(), &value).unwrap();
        let temp_path = staged.path().to_owned();
        drop(staged);
        assert!(!temp_path.exists());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        stage_json(dir.path(), &value)
            .unwrap()
            .persist(&path)
            .unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            serde_json::to_vec_pretty(&value).unwrap()
        );
    }

    #[test]
    fn physical_modules_keep_root_support_and_group_function_owners() {
        let first = "\nfn first() {}\n";
        let second = "\nfn second() { first(); }\n";
        let source = format!("support\n{first}{second}fn main() {{ second(); }}\n");
        let first_start = "support\n".len();
        let ranges = vec![
            emit::RustFunctionRange {
                source_file: "a.ts".into(),
                start: first_start,
                end: first_start + first.len(),
            },
            emit::RustFunctionRange {
                source_file: "b.ts".into(),
                start: first_start + first.len(),
                end: first_start + first.len() + second.len(),
            },
        ];
        let chunk = |id: &str, module: &str| emit::chunks::Chunk {
            id: id.into(),
            weight: 1,
            source_bytes: 1,
            contains_eager_modules: true,
            contains_lazy_modules: false,
            modules: vec![module.into()],
            static_chunks: vec![],
            dynamic_chunks: vec![],
        };
        let partition = emit::chunks::ChunkPlan {
            schema_version: 1,
            weight_model: "test",
            target_weight: 1,
            total_weight: 2,
            total_source_bytes: 2,
            chunks: vec![
                chunk("js_rust_chunk_0000", "a.ts"),
                chunk("js_rust_chunk_0001", "b.ts"),
            ],
        };
        let (root, modules) = split_rust_source(&source, &ranges, &partition).unwrap();
        assert_eq!(modules.len(), 2);
        assert!(root.contains("support\nmod js_rust_functions_0000;"));
        assert!(root.contains("fn main() { second(); }"));
        assert!(!root.contains("fn first()"));
        assert!(modules[0].source.contains("fn first()"));
        assert!(modules[1].source.contains("fn second() { first(); }"));
    }
}
