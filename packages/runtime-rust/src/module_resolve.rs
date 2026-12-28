// Node's CommonJS resolution for the requests a program computes at run time:
// `require.resolve(name)` and calls through a `require` held as a value. The
// modules of the program are linked into the executable; this only finds which
// file a request names.

/// What a request names.
pub enum ModuleTarget {
    /// A module Node provides, as it was requested.
    Builtin(String),
    File(String),
    Missing,
    /// The error Node reports for a request it rejects: code and message.
    Rejected(&'static str, String),
}

/// `module.builtinModules` of the pinned Node release, without the modules
/// that need the `node:` prefix.
const BUILTIN_MODULES: &[&str] = &[
    "_http_agent",
    "_http_client",
    "_http_common",
    "_http_incoming",
    "_http_outgoing",
    "_http_server",
    "_stream_duplex",
    "_stream_passthrough",
    "_stream_readable",
    "_stream_transform",
    "_stream_wrap",
    "_stream_writable",
    "_tls_common",
    "_tls_wrap",
    "assert",
    "assert/strict",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "dns/promises",
    "domain",
    "events",
    "fs",
    "fs/promises",
    "http",
    "http2",
    "https",
    "inspector",
    "inspector/promises",
    "module",
    "net",
    "os",
    "path",
    "path/posix",
    "path/win32",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "readline/promises",
    "repl",
    "stream",
    "stream/consumers",
    "stream/promises",
    "stream/web",
    "string_decoder",
    "sys",
    "timers",
    "timers/promises",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "util/types",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];
const PREFIXED_BUILTIN_MODULES: &[&str] = &["sea", "sqlite", "test", "test/reporters"];
const REQUIRE_CONDITIONS: &[&str] = &["node", "require", "module-sync", "node-addons", "default"];

/// The file or builtin that `request` names in the module at `importer`.
/// `linked` tells whether a path is a module of the program, whose source may
/// no longer exist where it was compiled.
pub fn module_resolve(
    request: &str,
    importer: &str,
    linked: &dyn Fn(&str) -> bool,
) -> ModuleTarget {
    if let Some(name) = request.strip_prefix("node:") {
        return if BUILTIN_MODULES.contains(&name) || PREFIXED_BUILTIN_MODULES.contains(&name) {
            ModuleTarget::Builtin(request.to_owned())
        } else {
            ModuleTarget::Rejected(
                "ERR_UNKNOWN_BUILTIN_MODULE",
                format!("No such built-in module: {request}"),
            )
        };
    }
    if BUILTIN_MODULES.contains(&request) {
        return ModuleTarget::Builtin(request.to_owned());
    }
    let files = ModuleFiles { linked };
    let directory = std::path::Path::new(importer)
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""));
    let relative = matches!(request, "." | "..")
        || request.starts_with("./")
        || request.starts_with("../")
        || (cfg!(windows) && (request.starts_with(".\\") || request.starts_with("..\\")));
    if relative || std::path::Path::new(request).is_absolute() {
        let folder = matches!(request, "." | "..")
            || request.ends_with('/')
            || request.ends_with("/.")
            || request.ends_with("/..");
        let path = module_path_join(directory, request);
        return match files.path(&path, folder) {
            Some(path) => ModuleTarget::File(path),
            None => ModuleTarget::Missing,
        };
    }
    if request.starts_with('#') {
        return files.package_import(request, directory);
    }
    let split = if request.starts_with('@') {
        request.match_indices('/').nth(1).map(|(index, _)| index)
    } else {
        request.find('/')
    };
    let (name, rest) = request.split_at(split.unwrap_or(request.len()));
    let mut folders = directory
        .ancestors()
        .filter(|folder| folder.file_name().is_none_or(|name| name != "node_modules"))
        .map(|folder| folder.join("node_modules"))
        .collect::<Vec<_>>();
    if let Some(paths) = std::env::var_os("NODE_PATH") {
        folders.extend(std::env::split_paths(&paths).filter(|path| !path.as_os_str().is_empty()));
    }
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let home = std::path::PathBuf::from(home);
        folders.push(home.join(".node_modules"));
        folders.push(home.join(".node_libraries"));
    }
    for folder in folders {
        let package = folder.join(name);
        if let Some(exports) = module_package_member(&package, "exports") {
            return files.package_exports(&package, &exports, &format!(".{rest}"));
        }
        let path = module_path_join(&folder, request);
        if let Some(path) = files.path(&path, request.ends_with('/')) {
            return ModuleTarget::File(path);
        }
    }
    ModuleTarget::Missing
}

/// `base` joined with a request, with `.` and `..` segments resolved.
fn module_path_join(base: &std::path::Path, request: &str) -> std::path::PathBuf {
    let mut path = std::path::PathBuf::new();
    for component in base.join(request).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                path.pop();
            }
            other => path.push(other),
        }
    }
    path
}

fn module_json_member(node: &JsonNode, name: &str) -> Option<JsonNode> {
    let JsonNode::Object(members) = node else {
        return None;
    };
    members
        .iter()
        .find(|(key, value)| key == name && !matches!(value, JsonNode::Null))
        .map(|(_, value)| module_json_clone(value))
}

fn module_json_clone(node: &JsonNode) -> JsonNode {
    match node {
        JsonNode::Null => JsonNode::Null,
        JsonNode::Bool(value) => JsonNode::Bool(*value),
        JsonNode::Number(value) => JsonNode::Number(*value),
        JsonNode::String(value) => JsonNode::String(value.clone()),
        JsonNode::Array(values) => JsonNode::Array(values.iter().map(module_json_clone).collect()),
        JsonNode::Object(members) => JsonNode::Object(
            members
                .iter()
                .map(|(key, value)| (key.clone(), module_json_clone(value)))
                .collect(),
        ),
    }
}

fn module_package_member(folder: &std::path::Path, name: &str) -> Option<JsonNode> {
    let text = std::fs::read_to_string(folder.join("package.json")).ok()?;
    module_json_member(&json_parse_node(&string(&text)).ok()?, name)
}

enum ModuleExport {
    Path(String),
    /// The conditions of the entry do not apply, or it is `null`.
    Unavailable,
}

struct ModuleFiles<'a> {
    linked: &'a dyn Fn(&str) -> bool,
}

impl ModuleFiles<'_> {
    fn file(&self, path: &std::path::Path) -> Option<String> {
        let text = path.to_str()?;
        // Modules of the program are named with forward slashes.
        let name = if cfg!(windows) { text.replace('\\', "/") } else { text.to_owned() };
        if (self.linked)(&name) {
            return Some(name);
        }
        if !path.is_file() {
            return None;
        }
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let real = real.to_str()?;
        Some(real.strip_prefix(r"\\?\").unwrap_or(real).to_owned())
    }

    fn file_or_extension(&self, path: &std::path::Path) -> Option<String> {
        self.file(path).or_else(|| self.extension(path))
    }

    fn extension(&self, path: &std::path::Path) -> Option<String> {
        [".js", ".json", ".node"].iter().find_map(|extension| {
            let mut path = path.as_os_str().to_owned();
            path.push(extension);
            self.file(std::path::Path::new(&path))
        })
    }

    fn path(&self, path: &std::path::Path, folder: bool) -> Option<String> {
        if !folder && let Some(found) = self.file_or_extension(path) {
            return Some(found);
        }
        if let Some(JsonNode::String(main)) = module_package_member(path, "main") {
            let main = module_path_join(path, main.to_utf8_lossy());
            if let Some(found) = self
                .file_or_extension(&main)
                .or_else(|| self.extension(&main.join("index")))
            {
                return Some(found);
            }
        }
        self.extension(&path.join("index"))
    }

    fn package_exports(
        &self,
        package: &std::path::Path,
        exports: &JsonNode,
        subpath: &str,
    ) -> ModuleTarget {
        let subpaths = matches!(exports, JsonNode::Object(members)
            if members.iter().any(|(key, _)| key.to_utf8_lossy().starts_with('.')));
        let export = if subpaths {
            self.mapped(exports, subpath)
        } else if subpath == "." {
            self.export(exports, "")
        } else {
            ModuleExport::Unavailable
        };
        let manifest = package.join("package.json");
        match export {
            ModuleExport::Path(target) => match self.file(&module_path_join(package, &target)) {
                Some(path) => ModuleTarget::File(path),
                None => ModuleTarget::Missing,
            },
            ModuleExport::Unavailable => ModuleTarget::Rejected(
                "ERR_PACKAGE_PATH_NOT_EXPORTED",
                if subpath == "." {
                    format!("No \"exports\" main defined in {}", manifest.display())
                } else {
                    format!(
                        "Package subpath '{subpath}' is not defined by \"exports\" in {}",
                        manifest.display()
                    )
                },
            ),
        }
    }

    fn package_import(&self, request: &str, directory: &std::path::Path) -> ModuleTarget {
        for folder in directory.ancestors() {
            if !folder.join("package.json").is_file() {
                continue;
            }
            if let Some(imports) = module_package_member(folder, "imports")
                && let ModuleExport::Path(target) = self.mapped(&imports, request)
            {
                if !target.starts_with("./") {
                    let importer = folder.join("package.json");
                    return module_resolve(&target, &importer.to_string_lossy(), self.linked);
                }
                return match self.file(&module_path_join(folder, &target)) {
                    Some(path) => ModuleTarget::File(path),
                    None => ModuleTarget::Missing,
                };
            }
            break;
        }
        ModuleTarget::Missing
    }

    /// The entry of an `exports` or `imports` map that matches `subpath`: the
    /// exact key, else the pattern with the longest prefix.
    fn mapped(&self, map: &JsonNode, subpath: &str) -> ModuleExport {
        let JsonNode::Object(members) = map else {
            return ModuleExport::Unavailable;
        };
        if let Some((_, value)) = members
            .iter()
            .find(|(key, _)| key == subpath && !subpath.contains('*'))
        {
            return self.export(value, "");
        }
        let mut best: Option<(usize, usize, &JsonNode, &str)> = None;
        for (key, value) in members {
            let key = key.to_utf8_lossy();
            let Some((prefix, suffix)) = key.split_once('*') else {
                continue;
            };
            if suffix.contains('*')
                || subpath.len() < key.len()
                || !subpath.starts_with(prefix)
                || !subpath.ends_with(suffix)
            {
                continue;
            }
            let order = (prefix.len(), key.len());
            if best.is_none_or(|(prefix, key, ..)| order > (prefix, key)) {
                let matched = &subpath[prefix.len()..subpath.len() - suffix.len()];
                best = Some((order.0, order.1, value, matched));
            }
        }
        best.map_or(ModuleExport::Unavailable, |(_, _, value, matched)| {
            self.export(value, matched)
        })
    }

    fn export(&self, target: &JsonNode, matched: &str) -> ModuleExport {
        match target {
            JsonNode::String(path) => {
                ModuleExport::Path(path.to_utf8_lossy().replace('*', matched))
            }
            JsonNode::Array(targets) => targets
                .iter()
                .map(|target| self.export(target, matched))
                .find(|export| matches!(export, ModuleExport::Path(_)))
                .unwrap_or(ModuleExport::Unavailable),
            JsonNode::Object(conditions) => conditions
                .iter()
                .filter(|(condition, _)| {
                    REQUIRE_CONDITIONS
                        .iter()
                        .any(|supported| condition == *supported)
                })
                .map(|(_, target)| self.export(target, matched))
                .find(|export| matches!(export, ModuleExport::Path(_)))
                .unwrap_or(ModuleExport::Unavailable),
            _ => ModuleExport::Unavailable,
        }
    }
}
