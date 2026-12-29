//! Project loading uses the pinned Rust tsconfig parser and filesystem host.
use source_frontend::{
    frontend::{
        bundled,
        compiler::{ProgramOptions, new_cached_fs_compiler_host},
        tsoptions::{ParseConfigHost, get_parsed_command_line_of_config_file},
        vfs::{Entries, FileInfo, Fs, FsError, osvfs_fs},
    },
    options::{CompilerOptions, Tristate},
    prelude::{JsxEmit, source_file_info},
    program, transpile,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use crate::frontend::path_for_frontend;
use crate::incremental::inputs;

struct Host {
    fs: Rc<dyn Fs>,
    cwd: String,
}

impl ParseConfigHost for Host {
    fn fs(&self) -> Rc<dyn Fs> {
        self.fs.clone()
    }
    fn get_current_directory(&self) -> String {
        self.cwd.clone()
    }
}

/// Read-only execution overlay for TSX. The checked program keeps the original
/// typed source; only the lowering program sees TypeScript's automatic JSX
/// runtime calls. Paths stay unchanged, so module resolution and the contract
/// catalog continue to refer to the authoritative project files.
struct JsxExecutionFs {
    inner: Rc<dyn Fs>,
    outputs: HashMap<String, String>,
}

impl Fs for JsxExecutionFs {
    fn use_case_sensitive_file_names(&self) -> bool {
        self.inner.use_case_sensitive_file_names()
    }
    fn file_exists(&self, path: &str) -> bool {
        self.inner.file_exists(path)
    }
    fn read_file(&self, path: &str) -> (String, bool) {
        if let Some(output) = self.outputs.get(path) {
            return (output.clone(), true);
        }
        self.inner.read_file(path)
    }
    fn write_file(&self, path: &str, data: &str) -> Result<(), FsError> {
        self.inner.write_file(path, data)
    }
    fn append_file(&self, path: &str, data: &str) -> Result<(), FsError> {
        self.inner.append_file(path, data)
    }
    fn remove(&self, path: &str) -> Result<(), FsError> {
        self.inner.remove(path)
    }
    fn chtimes(
        &self,
        path: &str,
        atime: Option<SystemTime>,
        mtime: Option<SystemTime>,
    ) -> Result<(), FsError> {
        self.inner.chtimes(path, atime, mtime)
    }
    fn directory_exists(&self, path: &str) -> bool {
        self.inner.directory_exists(path)
    }
    fn get_accessible_entries(&self, path: &str) -> Entries {
        self.inner.get_accessible_entries(path)
    }
    fn stat(&self, path: &str) -> Option<FileInfo> {
        self.inner.stat(path)
    }
    fn realpath(&self, path: &str) -> String {
        self.inner.realpath(path)
    }
}

pub(crate) fn contains_jsx(node: source_frontend::prelude::Node) -> bool {
    use source_frontend::prelude::SyntaxKind;
    if matches!(
        node.kind(),
        SyntaxKind::JsxElement | SyntaxKind::JsxSelfClosingElement | SyntaxKind::JsxFragment
    ) {
        return true;
    }
    let mut found = false;
    node.for_each_child(&mut |child| {
        found = contains_jsx(child);
        found
    });
    found
}

pub fn discover(input: &Path, explicit: Option<&Path>) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        let config = if path.is_dir() {
            path.join("tsconfig.json")
        } else {
            path.to_path_buf()
        };
        return std::fs::canonicalize(&config)
            .map(Some)
            .map_err(|e| format!("JSRN0001: project {}: {e}", config.display()));
    }
    for directory in input.parent().into_iter().flat_map(Path::ancestors) {
        let config = directory.join("tsconfig.json");
        if config.is_file() {
            return std::fs::canonicalize(config)
                .map(Some)
                .map_err(|e| e.to_string());
        }
    }
    Ok(None)
}

/// The TypeScript library directory the program is checked against: the
/// project's own `@typescript/native-preview` lib when it has one (redcode's
/// Bun workspace), otherwise the bundled one.
static PROJECT_LIBRARY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The standard library file name of `path` when it is one of the lib files
/// the program was checked against, bundled or from the project's library.
pub fn standard_lib_name(path: &str) -> Option<&str> {
    if let Some(name) = source_frontend::frontend::bundled::bundled_lib_name(path) {
        return Some(name);
    }
    let directory = PROJECT_LIBRARY.get()?;
    let name = path
        .strip_prefix(directory.as_str())?
        .trim_start_matches(['/', '\\']);
    (name.starts_with("lib.") && name.ends_with(".d.ts") && !name.contains(['/', '\\']))
        .then_some(name)
}

fn project_native_library(config: &Path) -> Option<String> {
    let platform = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        "linux" => "linux",
        _ => return None,
    };
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "arm" => "arm",
        _ => return None,
    };
    let package = format!("native-preview-{platform}-{architecture}");
    for directory in config.parent()?.ancestors() {
        let modules = directory.join("node_modules");
        let direct = modules.join("@typescript").join(&package).join("lib");
        if inputs::is_file(direct.join("lib.d.ts")) {
            return Some(path_for_frontend(&direct));
        }
        // Bun keeps optional platform packages in its content-addressed store
        // even when it does not expose a top-level symlink for them.
        let store = modules.join(".bun");
        let prefix = format!("@typescript+{package}@");
        let Ok(entries) = inputs::directory_names(&store) else {
            continue;
        };
        for entry in entries
            .into_iter()
            .filter(|name| name.to_string_lossy().starts_with(&prefix))
        {
            let candidate = store
                .join(entry)
                .join("node_modules")
                .join("@typescript")
                .join(&package)
                .join("lib");
            if inputs::is_file(candidate.join("lib.d.ts")) {
                return Some(path_for_frontend(&candidate));
            }
        }
    }
    None
}

/// TypeScript 6 stopped including every visible @types package by default.
/// Read the nearest installed compiler without executing project code. An
/// absent or unreadable version keeps the historical discovery behavior.
fn implicit_type_packages(config: &Path) -> Vec<String> {
    let manifest = config.parent().and_then(|parent| {
        parent
            .ancestors()
            .map(|dir| dir.join("node_modules/typescript/package.json"))
            .find(|path| inputs::is_file(path))
    });
    let major = manifest
        .and_then(|path| inputs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|json| {
            json.get("version")?
                .as_str()?
                .split_once('.')?
                .0
                .parse::<u32>()
                .ok()
        });
    if major.is_some_and(|version| version >= 6) {
        Vec::new()
    } else {
        vec!["*".into()]
    }
}

pub struct Loaded {
    pub options: ProgramOptions,
    pub checked: &'static source_frontend::core::GoProgram,
    /// Only the loader can designate its generated ambient declarations.
    pub console_prelude: Option<String>,
}

pub fn load(input: &Path, work: &Path, project: Option<&Path>) -> Result<Loaded, String> {
    let loaded = load_project(input, work, project, false)?;
    // Shared client/server packages may expose web platform types in their
    // declarations even when the entry point is plain server-side JavaScript.
    // Keep the small default library unless a dependency actually needs more.
    if project.is_some()
        || !matches!(
            input.extension().and_then(|ext| ext.to_str()),
            Some("js" | "mjs" | "cjs")
        )
    {
        return Ok(loaded);
    }
    let missing_ambient = {
        let _scope = source_frontend::core::enter_program(Some(loaded.checked));
        let declarations = program::source_files()
            .into_iter()
            .filter(|&file| {
                let info = source_file_info(file);
                info.is_declaration_file
                    && standard_lib_name(&info.file_name).is_none()
                    && Some(info.file_name.as_str()) != loaded.console_prelude.as_deref()
            })
            .collect::<Vec<_>>();
        if declarations.is_empty() {
            return Ok(loaded);
        }
        program::bind_all();
        declarations.into_iter().any(|file| {
            program::get_semantic_diagnostics(file)
                .iter()
                .any(|diagnostic| diagnostic.code == 2304)
        })
    };
    if !missing_ambient {
        return Ok(loaded);
    }
    // Recheck the entire graph with the real ambient declarations. Never
    // discard an error or inject placeholder types for unresolved names.
    source_frontend::program::release_program(loaded.checked);
    drop(loaded);
    load_project(input, work, None, true)
}

fn load_project(
    input: &Path,
    work: &Path,
    project: Option<&Path>,
    web_types: bool,
) -> Result<Loaded, String> {
    let source = path_for_frontend(input);
    let mut console_prelude = None;
    let config_path = if let Some(project) = project {
        project.to_path_buf()
    } else {
        let prelude = work.join("native-console.d.ts");
        console_prelude = Some(path_for_frontend(&prelude));
        // Compatible with global Console declarations brought in by type references.
        std::fs::write(&prelude, "interface Console { log(...values: unknown[]): void; info(...values: unknown[]): void; debug(...values: unknown[]): void; warn(...values: unknown[]): void; error(...values: unknown[]): void; }\ndeclare var console: Console;\n").map_err(|e| e.to_string())?;
        let config = work.join("tsconfig.json");
        let mut json = serde_json::json!({ "compilerOptions": {
            "target": "es2022", "lib": ["es2022"], "strict": true, "types": [],
            "noEmit": true, "allowJs": true,
            "module": "esnext", "moduleResolution": "bundler", "allowImportingTsExtensions": true,
            "verbatimModuleSyntax": true,
        }, "files": [source, path_for_frontend(&prelude)] });
        if web_types {
            // lib.dom provides Console as well.
            console_prelude = None;
            json["compilerOptions"]["lib"] = serde_json::json!(["es2022", "dom", "dom.iterable"]);
            json["files"] = serde_json::json!([source]);
        }
        // Omit checkJs for standalone JavaScript. The checker then applies
        // plain JS diagnostics per file and honors @ts-check. Keep strict
        // (including noImplicitAny) for any TypeScript in the same graph.
        if !matches!(
            input.extension().and_then(|ext| ext.to_str()),
            Some("js" | "mjs" | "cjs")
        ) {
            json["compilerOptions"]["checkJs"] = true.into();
        }
        std::fs::write(
            &config,
            serde_json::to_vec(&json).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        config
    };
    // Type directive discovery (`node_modules/@types`) is rooted at the
    // project's directory.  Using the compiler process cwd made an explicit
    // project work only when js-rust happened to be launched from that
    // workspace; package-local Bun/Node globals then disappeared when the
    // same command was launched from js-rust itself or an IDE.
    let cwd = path_for_frontend(
        config_path
            .parent()
            .ok_or_else(|| "JSRN0001: project configuration has no directory".to_string())?,
    );
    let fs = bundled::wrap_fs(inputs::wrap(osvfs_fs()));
    let host = Host {
        fs: fs.clone(),
        cwd: cwd.clone(),
    };
    let overrides = CompilerOptions {
        no_emit: Tristate::True,
        checkers: Some(1),
        ..Default::default()
    };
    let (config, errors) = get_parsed_command_line_of_config_file(
        &path_for_frontend(&config_path),
        Some(&overrides),
        None,
        &host,
        None,
    );
    if !errors.is_empty() {
        return Err(errors
            .iter()
            .map(|d| {
                format!(
                    "error TS{}: {}",
                    d.code,
                    d.localize(&source_frontend::locale::DEFAULT)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let mut config =
        config.ok_or_else(|| "JSRN0001: project configuration could not be loaded".to_string())?;
    // The native frontend models TypeScript's implicit `node_modules/@types`
    // lookup with a `*` entry. Explicit lists, including inherited empty
    // arrays, take precedence over the installed compiler's default.
    let compiler = Rc::make_mut(&mut config.parsed_config.compiler_options);
    if compiler.types.is_none() {
        compiler.types = Some(implicit_type_packages(&config_path));
    }
    let mut roots = vec![source];
    // Keep ambient project declarations, while excluding unrelated executable roots/tests.
    roots.extend(
        config
            .parsed_config
            .file_names
            .iter()
            .filter(|name| is_declaration(name))
            .cloned(),
    );
    roots.sort();
    roots.dedup();
    let config = config.with_file_names(roots);
    let library_path = std::env::var("JS_RUST_TYPESCRIPT_LIB")
        .ok()
        .filter(|path| inputs::is_file(Path::new(path).join("lib.d.ts")))
        .or_else(|| project_native_library(&config_path))
        .unwrap_or_else(bundled::lib_path);
    if std::env::var_os("JS_RUST_TRACE_PROJECT").is_some() {
        eprintln!("js-rust TypeScript library: {library_path}");
    }
    let _ = PROJECT_LIBRARY.set(library_path.clone());
    let host = new_cached_fs_compiler_host(&cwd, fs, &library_path, None, None, None);
    let mut options = ProgramOptions {
        host,
        config: Rc::new(config),
        use_source_of_project_reference: false,
        single_threaded: Tristate::True,
        typings_location: String::new(),
        project_name: String::new(),
        create_module_resolver: None,
        skip_module_resolution: false,
    };
    let program = version(options.clone());
    // A declaration imported by a package can reference Node. The checked
    // program and the contract resolver both follow that declaration. Do
    // not promote its globals to runtime roots in a standalone plain JS
    // graph. Doing so changes the inferred ABI of unrelated require() calls
    // whenever a dependency adds a type-only reference. Direct references
    // still resolve from source. Preserve ambient roots for project builds,
    // TypeScript and files with an explicit checking directive.
    if options
        .config
        .parsed_config
        .compiler_options
        .types
        .as_ref()
        .is_some_and(Vec::is_empty)
    {
        let _scope = source_frontend::core::enter_program(Some(program));
        let files = program::source_files();
        let plain_js = project.is_none()
            && files.iter().all(|&file| {
                let info = source_file_info(file);
                info.is_declaration_file
                    || info.file_name.ends_with(".json")
                    || source_frontend::ast::is_plain_js_file(
                        file,
                        options.config.parsed_config.compiler_options.check_js,
                    )
            });
        let mut roots = options.config.parsed_config.file_names.clone();
        let before = roots.len();
        for file in files.into_iter().filter(|_| !plain_js) {
            let name = source_file_info(file).file_name.to_string();
            if name.replace('\\', "/").ends_with("/@types/node/index.d.ts") {
                roots.push(name);
            }
        }
        if roots.len() != before {
            roots.sort();
            roots.dedup();
            options.config = Rc::new(options.config.with_file_names(roots));
        }
    }
    Ok(Loaded {
        options,
        checked: program,
        console_prelude,
    })
}

/// The typed program has already passed diagnostics. Resolve package runtime
/// exports with the same Rust resolver, keeping declarations for checking only.
pub fn execution_view(mut options: ProgramOptions) -> &'static source_frontend::core::GoProgram {
    // Runtime lowering needs the executable source behind composite project
    // references. TypeScript's ordinary consumer view redirects workspace
    // imports to declaration outputs such as node_modules/.ts-dist/*.d.ts;
    // following the reference back to source preserves the checked public
    // contract while giving the native module graph an actual body to lower.
    options.use_source_of_project_reference = true;
    let mut config = options
        .config
        .with_file_names(options.config.parsed_config.file_names.clone());
    let compiler = Rc::make_mut(&mut config.parsed_config.compiler_options);
    compiler.no_dts_resolution = Tristate::True;
    compiler.allow_js = Tristate::True;
    let conditions = compiler.custom_conditions.get_or_insert_default();
    if !conditions.iter().any(|condition| condition == "node") {
        conditions.push("node".into());
    }
    // Consumers are checked against the public declarations in the first
    // program. JS bodies supply separate inference for native lowering.
    compiler.check_js = Tristate::False;
    // A compiler must load package implementations beyond tsc's default
    // zero-depth JS inference boundary. The loader deduplicates cycles.
    compiler.max_node_module_js_depth = Some(i64::MAX);
    options.config = Rc::new(config);

    // TypeScript's Node resolver performs extension substitution even with
    // `noDtsResolution`: an export that names `dist/index.js` can therefore
    // still be recorded as the adjacent `dist/index.d.ts`.  Keep that file as
    // the checker contract, but load the executable sibling as a separate
    // root so module planning can select its body.  Only resolved declaration
    // targets are considered; this does not search for or invent package
    // entry points outside the authoritative resolver result.
    let initial = version(options.clone());
    let (runtime_roots, mut jsx_files) = {
        let _scope = source_frontend::core::enter_program(Some(initial));
        let mut roots = Vec::new();
        let mut jsx = HashSet::new();
        let all_files = program::source_files().into_iter().collect::<Vec<_>>();
        for file in program::source_files() {
            let file_name = source_file_info(file).file_name.to_string();
            if is_declaration(&file_name) {
                continue;
            }
            if file_name.ends_with(".tsx") {
                let found = contains_jsx(file);
                if std::env::var_os("JS_RUST_TRACE_JSX").is_some() {
                    eprintln!("js-rust jsx source: {file_name} contains={found}");
                }
                if found {
                    jsx.insert(file_name);
                }
            }
            for statement in file.statements() {
                let Some(specifier) = crate::frontend::modules::runtime_specifier(statement) else {
                    continue;
                };
                let Some(resolved) =
                    program::get_resolved_module_from_module_specifier(file, specifier)
                else {
                    continue;
                };
                if let Some(runtime) = resolve_runtime_module(
                    &source_file_info(file).file_name,
                    specifier.text(),
                    &resolved.resolved_file_name,
                ) && inputs::is_file(Path::new(&runtime))
                {
                    roots.push(runtime);
                }
            }
            // `import(name)` inside `function load(name)`: load the package
            // body behind each literal its callers pass (planning narrows
            // this name-based candidate set to the exact call sites).
            for import in crate::frontend::parameter_imports::parameter_imports(file) {
                // An unresolvable set is reported by module planning.
                let files = all_files.clone();
                let literals = program::with_type_checker_for_file(file, move |checker| {
                    crate::frontend::parameter_imports::checked_literals(checker, &files, &import)
                })
                .unwrap_or_default();
                for literal in literals {
                    if let Some(runtime) = resolve_runtime_module(
                        &source_file_info(file).file_name,
                        literal.text(),
                        "",
                    ) && inputs::is_file(Path::new(&runtime))
                    {
                        roots.push(runtime);
                    }
                }
            }
            // @protobufjs/inquire's disguised require: load each candidate
            // module resolvable from the evaluating file.
            if crate::frontend::commonjs::has_disguised_require(file) {
                for name in crate::frontend::commonjs::disguised_require_candidates(&all_files) {
                    if crate::builtins::module(&name).is_none()
                        && let Some(runtime) =
                            resolve_runtime_module(&source_file_info(file).file_name, &name, "")
                        && inputs::is_file(Path::new(&runtime))
                    {
                        roots.push(runtime);
                    }
                }
            }
            roots.extend(crate::frontend::commonjs::joined_json_inputs(file));
            // `const require = createRequire(import.meta.url)`: load each
            // literal request resolvable from this file.
            for name in crate::frontend::commonjs::created_require_requests(file) {
                if crate::builtins::module(&name).is_none()
                    && let Some(runtime) =
                        resolve_runtime_module(&source_file_info(file).file_name, &name, "")
                    && inputs::is_file(Path::new(&runtime))
                {
                    roots.push(runtime);
                }
            }
            for (_, specifier) in crate::frontend::modules::dynamic_imports(file) {
                let declaration =
                    program::get_resolved_module_from_module_specifier(file, specifier)
                        .map(|resolved| resolved.resolved_file_name)
                        .unwrap_or_default();
                if let Some(runtime) = resolve_runtime_module(
                    &source_file_info(file).file_name,
                    specifier.text(),
                    &declaration,
                ) && inputs::is_file(Path::new(&runtime))
                {
                    roots.push(runtime);
                }
            }
        }
        roots.sort();
        roots.dedup();
        (roots, jsx)
    };
    jsx_files.extend(
        runtime_roots
            .iter()
            .filter(|path| path.ends_with(".tsx"))
            .cloned(),
    );
    if std::env::var_os("JS_RUST_TRACE_JSX").is_some() {
        eprintln!("js-rust jsx execution files: {}", jsx_files.len());
    }
    if runtime_roots.is_empty() && jsx_files.is_empty() {
        return initial;
    }
    let mut roots = options.config.parsed_config.file_names.clone();
    roots.extend(runtime_roots);
    roots.sort();
    roots.dedup();
    options.config = Rc::new(options.config.with_file_names(roots));
    if !jsx_files.is_empty() {
        let base = options.host.fs();
        let current_directory = options.host.get_current_directory();
        let default_library_path = options.host.default_library_path();
        let mut jsx_options = options
            .config
            .parsed_config
            .compiler_options
            .as_ref()
            .clone();
        // Preserve the project's jsxImportSource, but lower `preserve` syntax
        // into its standard automatic runtime ABI for the execution checker.
        jsx_options.jsx = JsxEmit::REACT_JSX;
        // Transpilation owns short-lived frontend program state. Complete it
        // before the execution program starts parsing through the overlay;
        // invoking it recursively from Fs::read_file would corrupt the active
        // parser's global program store.
        let mut outputs = HashMap::new();
        for path in &jsx_files {
            let (source, ok) = base.read_file(path);
            if !ok {
                continue;
            }
            let output = transpile::transpile_module(
                &source_frontend::gostd::context::background(),
                &source,
                transpile::Options {
                    compiler_options: Some(jsx_options.clone()),
                    file_name: path.clone(),
                    report_diagnostics: false,
                },
            )
            .map(|output| output.output_text)
            .unwrap_or(source);
            if std::env::var_os("JS_RUST_TRACE_JSX").is_some() {
                eprintln!("js-rust jsx overlay transformed: {path}");
            }
            outputs.insert(path.clone(), output);
        }
        let overlay: Rc<dyn Fs> = Rc::new(JsxExecutionFs {
            inner: base,
            outputs,
        });
        options.host = new_cached_fs_compiler_host(
            &current_directory,
            overlay,
            &default_library_path,
            None,
            None,
            None,
        );
    }
    version(options)
}

/// Discover public contracts imported exclusively by JavaScript implementations.
/// Resolution still uses the project's exports/conditions, never sibling guessing.
pub fn contract_view(
    mut options: ProgramOptions,
    mut roots: Vec<String>,
) -> &'static source_frontend::core::GoProgram {
    options.use_source_of_project_reference = true;
    roots.extend(options.config.parsed_config.file_names.iter().cloned());
    roots.sort();
    roots.dedup();
    let mut config = options.config.with_file_names(roots);
    let compiler = Rc::make_mut(&mut config.parsed_config.compiler_options);
    compiler.no_dts_resolution = Tristate::False;
    compiler.allow_js = Tristate::True;
    compiler.check_js = Tristate::False;
    compiler.max_node_module_js_depth = Some(i64::MAX);
    options.config = Rc::new(config);
    version(options)
}

fn version(options: ProgramOptions) -> &'static source_frontend::core::GoProgram {
    let _parse_scope = source_frontend::core::enter_program(None);
    let native = Rc::new(source_frontend::frontend::compiler::new_program(options));
    program::new_program_version(&native, None)
}

fn is_declaration(path: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
}

pub(crate) fn runtime_sibling(path: &str) -> Option<String> {
    [(".d.mts", ".mjs"), (".d.cts", ".cjs"), (".d.ts", ".js")]
        .into_iter()
        .find_map(|(declaration, runtime)| {
            path.strip_suffix(declaration)
                .map(|stem| format!("{stem}{runtime}"))
        })
}

fn package_parts(specifier: &str) -> Option<(String, String)> {
    if specifier.starts_with('.') || specifier.starts_with('/') || specifier.contains(':') {
        return None;
    }
    let mut parts = specifier.split('/');
    let first = parts.next()?;
    let (name, rest) = if first.starts_with('@') {
        let second = parts.next()?;
        (format!("{first}/{second}"), parts.collect::<Vec<_>>())
    } else {
        (first.to_string(), parts.collect::<Vec<_>>())
    };
    Some((name, rest.join("/")))
}

fn manifest_name(root: &Path) -> Option<String> {
    let bytes = inputs::read(root.join("package.json")).ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()?
        .get("name")?
        .as_str()
        .map(str::to_string)
}

fn package_root(importer: &str, declaration: &str, package: &str) -> Option<PathBuf> {
    // First prefer the package that owns the declaration, except for an
    // external `@types/*` contract whose runtime is a different package.
    for ancestor in Path::new(declaration).ancestors() {
        if inputs::is_file(ancestor.join("package.json"))
            && manifest_name(ancestor).as_deref() == Some(package)
        {
            return Some(ancestor.to_path_buf());
        }
    }
    // Node's lookup walks parent directories. This also follows Bun's
    // node_modules symlinks without depending on the layout of its store.
    for ancestor in Path::new(importer).parent()?.ancestors() {
        let candidate = ancestor.join("node_modules").join(package);
        if inputs::is_file(candidate.join("package.json")) {
            return inputs::canonicalize(&candidate).ok().or(Some(candidate));
        }
    }
    None
}

fn export_target(value: &serde_json::Value, wildcard: Option<&str>) -> Option<String> {
    match value {
        serde_json::Value::String(path) => Some(match wildcard {
            Some(value) => path.replace('*', value),
            None => path.clone(),
        }),
        serde_json::Value::Array(values) => values
            .iter()
            .find_map(|value| export_target(value, wildcard)),
        serde_json::Value::Object(map) => {
            // Match the execution view's Node/ESM conditions and explicitly
            // skip declaration-only branches.
            for condition in ["node", "import", "module", "bun", "default"] {
                if let Some(value) = map.get(condition)
                    && let Some(path) = export_target(value, wildcard)
                {
                    return Some(path);
                }
            }
            map.iter()
                .filter(|(condition, _)| condition.as_str() != "types")
                .find_map(|(_, value)| export_target(value, wildcard))
        }
        _ => None,
    }
}

fn manifest_runtime(root: &Path, subpath: &str) -> Option<PathBuf> {
    let bytes = inputs::read(root.join("package.json")).ok()?;
    let manifest = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    let target = if let Some(exports) = manifest.get("exports") {
        let key = if subpath.is_empty() {
            ".".to_string()
        } else {
            format!("./{subpath}")
        };
        match exports {
            serde_json::Value::Object(map) if map.keys().any(|key| key.starts_with('.')) => {
                if let Some(value) = map.get(&key) {
                    export_target(value, None)
                } else {
                    map.iter().find_map(|(pattern, value)| {
                        let (prefix, suffix) = pattern.split_once('*')?;
                        let wildcard = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
                        export_target(value, Some(wildcard))
                    })
                }
            }
            _ if subpath.is_empty() => export_target(exports, None),
            _ => None,
        }
    } else if subpath.is_empty() {
        manifest
            .get("module")
            .and_then(serde_json::Value::as_str)
            .or_else(|| manifest.get("main").and_then(serde_json::Value::as_str))
            .map_or_else(
                || Some("index.js".to_string()),
                |path| Some(path.to_string()),
            )
    } else {
        Some(subpath.to_string())
    }?;
    let path = root.join(target.trim_start_matches("./"));
    inputs::is_file(&path).then_some(path)
}

pub(crate) fn resolve_runtime_module(
    importer: &str,
    specifier: &str,
    declaration: &str,
) -> Option<String> {
    if !declaration.is_empty()
        && !is_declaration(declaration)
        && inputs::is_file(Path::new(declaration))
    {
        let runtime =
            inputs::canonicalize(declaration).unwrap_or_else(|_| PathBuf::from(declaration));
        return Some(path_for_frontend(&runtime));
    }
    if let Some(sibling) = runtime_sibling(declaration)
        && inputs::is_file(Path::new(&sibling))
    {
        return Some(sibling);
    }
    if specifier.starts_with('.') {
        let runtime = Path::new(importer).parent()?.join(specifier);
        if inputs::is_file(&runtime) {
            let runtime = inputs::canonicalize(&runtime).unwrap_or(runtime);
            return Some(path_for_frontend(&runtime));
        }
    }
    let (package, subpath) = package_parts(specifier)?;
    let root = package_root(importer, declaration, &package)?;
    let runtime = manifest_runtime(&root, &subpath)?;
    let runtime = inputs::canonicalize(&runtime).unwrap_or(runtime);
    Some(path_for_frontend(&runtime))
}

#[cfg(test)]
mod implicit_types_tests {
    use super::*;

    #[test]
    fn nearest_installed_typescript_controls_ambient_discovery() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("app");
        let config = nested.join("tsconfig.json");
        let install = |root: &Path, version: &str| {
            let package = root.join("node_modules/typescript");
            std::fs::create_dir_all(&package).unwrap();
            let manifest = serde_json::json!({"version": version});
            std::fs::write(package.join("package.json"), manifest.to_string()).unwrap();
        };
        install(temp.path(), "5.9.3");
        assert_eq!(implicit_type_packages(&config), ["*"]);
        install(&nested, "6.0.3");
        assert!(implicit_type_packages(&config).is_empty());
        install(&nested, "6.1.0-beta");
        assert!(implicit_type_packages(&config).is_empty());
        install(&nested, "invalid");
        assert_eq!(implicit_type_packages(&config), ["*"]);
    }
}
