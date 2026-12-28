//! Persistent Cargo graphs for generated programs. The entry lock protects
//! publication and the copy out of Cargo's target directory against concurrent
//! builds of the same entry. Each library has its own content-addressed path.
//! Cargo still checks toolchain, flags, runtime and transitive dependencies.
mod split;
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Owner {
    pub body: std::ops::Range<usize>,
    pub frames: Option<std::ops::Range<usize>>,
    pub group: usize,
}
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Stage {
    pub ranges: Vec<Owner>,
    pub uses_runtime: bool,
}

impl Stage {
    pub fn new(
        rust: &super::emit::RustEmission,
        plan: &super::emit::chunks::ChunkPlan,
        uses_runtime: bool,
    ) -> Result<Self, String> {
        if rust.frame_ranges.len() != rust.function_ranges.len() {
            return Err("JSRN9001: inconsistent function and frame ranges".into());
        }
        let owners = plan
            .chunks
            .iter()
            .enumerate()
            .flat_map(|(idx, chunk)| chunk.modules.iter().map(move |file| (file.as_str(), idx)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let ranges = rust
            .function_ranges
            .iter()
            .zip(&rust.frame_ranges)
            .map(|(r, frames)| Owner {
                body: r.start..r.end,
                frames: frames.clone(),
                group: owners
                    .get(r.source_file.as_str())
                    .copied()
                    .unwrap_or(plan.chunks.len()),
            })
            .collect();
        Ok(Self {
            ranges,
            uses_runtime,
        })
    }

    pub fn translate(base: &Path) -> Result<Self, String> {
        // Forward all validated build options. A final --out redirects
        // sidecars into the parent's private temporary directory.
        let result = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("__stage-crates")
            .args(std::env::args_os().skip(2))
            .arg("--out")
            .arg(base)
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| format!("JSRN0003: starting frontend: {e}"))?;
        if !result.status.success() {
            return Err(format!("JSRN0003: frontend exited with {}", result.status));
        }
        serde_json::from_slice(&result.stdout)
            .map_err(|e| format!("JSRN9001: invalid frontend partition metadata: {e}"))
    }
}

fn write_changed(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    super::atomic_write(path, bytes)
}
fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}
fn quoted(path: &Path) -> Result<String, String> {
    serde_json::to_string(&super::frontend::path_for_frontend(path)).map_err(|e| e.to_string())
}

fn library(root: &Path, name: &str, lib: &str, src: &str) -> Result<PathBuf, String> {
    let mut key = blake3::Hasher::new();
    key.update(lib.as_bytes());
    key.update(src.as_bytes());
    let digest = key.finalize().to_hex();
    let folder = root.join(format!("{name}_{}", &digest[..24]));
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    write_changed(&folder.join("lib.rs"), src.as_bytes())?;
    write_changed(&folder.join("Cargo.toml"), lib.as_bytes())?;
    Ok(folder)
}

/// Symbols only help to read a native backtrace of the generated program.
pub(crate) fn strip_option() -> &'static str {
    if std::env::var_os("JS_RUST_KEEP_SYMBOLS").is_some() {
        "strip=none"
    } else {
        "strip=symbols"
    }
}

pub(crate) fn compile(
    source: String,
    owners: Vec<Owner>,
    entry: &Path,
    work: &Path,
    uses_runtime: bool,
    release: bool,
    limit: usize,
    compact: bool,
) -> Result<PathBuf, String> {
    let plan = split::partition(&source, limit, &owners, compact)
        .map_err(|e| format!("JSRN9001: crate partition: {e}"))?;
    let sqlite = source.contains("runtime::sqlite_");
    drop(source);
    let compiler_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = crate::native_target();
    let target = std::path::absolute(target).map_err(|e| e.to_string())?;
    let id = hash(entry.as_os_str().as_encoded_bytes());
    let base = format!("js_app_{}", &id[..20]);
    let root = target.join("graphs-v1").join(&base);
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("build.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let runtime = compiler_root.join("../runtime-rust");
    let mut shared = String::from("ryu-js=\"=1.0.2\"\n");
    let mut patches = String::new();
    let mut lock_seed = Vec::new();
    if uses_runtime {
        let runtime = fs::canonicalize(runtime).map_err(|e| e.to_string())?;
        let features = if sqlite {
            ", features=[\"sqlite\"]"
        } else {
            ""
        };
        shared.push_str(&format!(
            "reddb-io-js-rust-runtime={{path={}, default-features=false{features}}}\n",
            quoted(&runtime)?
        ));
        patches = format!(
            "[patch.crates-io]\nzlib-rs={{path={}}}\nurl={{path={}}}\n",
            quoted(&runtime.join("vendor/zlib-rs"))?,
            quoted(&runtime.join("vendor/url"))?
        );
        lock_seed = fs::read(runtime.join("Cargo.lock")).map_err(|e| e.to_string())?;
    }
    let package = |name: &str| {
        format!("[package]\nname=\"{name}\"\nversion=\"0.0.0\"\nedition=\"2024\"\npublish=false\n")
    };
    let mut manifest = format!(
        "{}[[bin]]\nname=\"{base}\"\npath=\"main.rs\"\n[dependencies]\n{shared}",
        package(&base)
    );
    let mut interface = String::new();
    let count = plan.libs.len();
    let bridge_count = plan.bridges.len();
    let mut deps_by_part = Vec::with_capacity(count);
    let mut large_parts = Vec::new();
    for (i, src) in plan.libs.into_iter().enumerate() {
        if compact && (plan.dense_units.contains(&i) || large_codegen_unit(&src)) {
            large_parts.push(i);
        }
        let name = format!("{base}_p{i}");
        let deps = if i == 0 { "" } else { &interface };
        let lib = format!(
            "{}[lib]\npath=\"lib.rs\"\n[dependencies]\n{shared}{deps}",
            package(&name)
        );
        let folder = library(&root, &format!("p{i}"), &lib, &src)?;
        let dep = format!(
            "js_part_{i}={{package=\"{name}\", path={}}}\n",
            quoted(&folder)?
        );
        if i == 0 {
            interface = dep.clone();
        }
        manifest.push_str(&dep);
        deps_by_part.push(dep);
    }
    for (i, bridge) in plan.bridges.into_iter().enumerate() {
        let name = format!("{base}_b{i}");
        let mut lib = format!("{}[lib]\npath=\"lib.rs\"\n[dependencies]\n", package(&name));
        for index in bridge.dependencies {
            lib.push_str(&deps_by_part[index]);
        }
        let folder = library(&root, &format!("b{i}"), &lib, &bridge.source)?;
        manifest.push_str(&format!(
            "js_bridge_{i}={{package=\"{name}\", path={}}}\n",
            quoted(&folder)?
        ));
    }
    manifest.push_str(&patches);
    manifest.push_str("[profile.dev]\ndebug=0\nincremental=false\n[profile.release]\ndebug=0\nincremental=false\n");
    if compact {
        manifest.push_str("opt-level=\"z\"\nlto=\"off\"\ncodegen-units=64\n");
        // The shared helpers participate in most calls and property reads.
        // Keep inlining size-aware, including the unwind paths it duplicates.
        // Dense initializers still use the memory fallback below.
        for i in 0..plan.support_units {
            if !large_parts.contains(&i) {
                manifest.push_str(&format!(
                    "[profile.release.package.{base}_p{i}]\nopt-level=\"s\"\ncodegen-units=16\n"
                ));
            }
        }
        for i in &large_parts {
            manifest.push_str(&format!(
                "[profile.release.package.{base}_p{i}]\nopt-level=0\ncodegen-units=16\n"
            ));
        }
    }
    for i in 0..count {
        manifest.push_str(&format!(
            "[profile.dev.package.{base}_p{i}]\ncodegen-units=16\n"
        ));
    }
    write_changed(&root.join("Cargo.toml"), manifest.as_bytes())?;
    write_changed(&root.join("main.rs"), plan.root.as_bytes())?;
    let lock_id = hash(&lock_seed);
    if !lock_seed.is_empty()
        && fs::read_to_string(root.join("seed")).ok().as_deref() != Some(&lock_id)
    {
        write_changed(&root.join("Cargo.lock"), &lock_seed)?;
        write_changed(&root.join("seed"), lock_id.as_bytes())?;
    }
    let trace = std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|v| v == "1");
    if trace {
        if compact {
            eprintln!("js-rust: compact reduced optimization for libraries {large_parts:?}");
        }
        eprintln!(
            "js-rust: {count} libraries, {} typed imports, {bridge_count} bridges, {} bytes in root, {}",
            plan.imports,
            plan.root.len(),
            root.display()
        );
    }
    drop(plan.root);
    let mut cargo = super::application_cargo();
    cargo
        .current_dir(&root)
        .args([
            "rustc",
            "--offline",
            "--keep-going",
            "--jobs",
            "1",
            "--message-format=json",
            "--target-dir",
        ])
        .arg(&target)
        .arg("--bin")
        .arg(&base)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_BUILD_JOBS", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if release {
        cargo.arg("--release");
    }
    cargo.args(["--", "-C", strip_option()]);
    if cfg!(all(windows, target_env = "msvc")) {
        cargo.args(["-C", "link-arg=/STACK:16777216"]);
    }
    let mut child = cargo
        .spawn()
        .map_err(|e| format!("JSRN0003: cannot start Cargo: {e}"))?;
    let mut fresh = Vec::new();
    let mut built = Vec::new();
    let mut exe = None;
    let stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut tail = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if trace {
                eprintln!("{line}");
            }
            if tail.len() > 32768 {
                tail.clear();
            }
            tail.push_str(&line);
            tail.push('\n');
        }
        tail
    });
    let mut diagnostics = String::new();
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match value["reason"].as_str() {
            Some("compiler-artifact") => {
                let name = value["target"]["name"].as_str().unwrap_or_default();
                if name.starts_with(&base) {
                    let list = if value["fresh"] == true {
                        &mut fresh
                    } else {
                        &mut built
                    };
                    list.push(name.to_owned());
                    if name == base {
                        exe = value["executable"].as_str().map(PathBuf::from);
                    }
                }
            }
            Some("compiler-message")
                if value["message"]["level"] == "error" && diagnostics.len() < 128 * 1024 =>
            {
                let msg = &value["message"];
                if let Some(span) = msg["spans"].as_array().and_then(|s| s.first()) {
                    diagnostics.push_str(&format!(
                        "{}:{}:{}: ",
                        span["file_name"], span["line_start"], span["column_start"]
                    ));
                }
                diagnostics.push_str(msg["message"].as_str().unwrap_or("Rust error"));
                diagnostics.push('\n');
            }
            _ => {}
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let tail = errors.join().map_err(|_| "failed reading Cargo output")?;
    let report = serde_json::json!({"libraries":count,"bridges":bridge_count,"imports":plan.imports,"fresh":fresh,"built":built,"success":status.success()});
    super::atomic_write(&root.join("last-build.json"), report.to_string().as_bytes())?;
    if trace {
        eprintln!(
            "js-rust: crates built={} fresh={}",
            built.len(),
            fresh.len()
        );
    }
    if !status.success() {
        return Err(format!(
            "JSRN0003: Rust compilation failed:\n{diagnostics}{tail}"
        ));
    }
    let dest = work.join(if cfg!(windows) {
        "program.exe"
    } else {
        "program"
    });
    fs::copy(exe.ok_or("Cargo did not produce an executable")?, &dest)
        .map_err(|e| e.to_string())?;
    Ok(dest)
}

// Only one large function or impl should trigger this guard. LLVM may
// exhaust its stack optimizing a dense match or thousands of writes.
fn dense_item(item: &str) -> bool {
    item.len() >= 400_000
        && (item.matches("=>").take(3_000).count() == 3_000
            || item.matches("native_value_set(").take(3_000).count() == 3_000
            || item.matches("literal_entries.push(").take(3_000).count() == 3_000)
}

// Count the entire translation unit including typed imports. LLVM sees the
// shared layouts and large dispatch tables even when the body budget is met.
// Small accessors can be optimized cheaply. Very large bodies with thousands
// of match arms put much more pressure on the optimizer per function.
fn large_codegen_unit(source: &str) -> bool {
    if source.len() < 400_000 {
        return false;
    }
    let body = source
        .split_once("pub struct JsLinks_")
        .map_or(source, |(s, _)| s);
    source.len() >= 5_000_000
        || (source.len() >= 3_000_000
            && body.len() >= 1_750_000
            && body.matches("\npub fn ").count() < 150
            && body.matches("=>").count() >= 8000)
}

#[cfg(test)]
mod profile_tests {
    #[test]
    fn large_dispatch_is_distinct_from_many_small_accessors() {
        let dense = format!(
            "{}\npub fn table() {{ {} }}",
            " ".repeat(1_700_000),
            "a => 1, ".repeat(55_000)
        );
        assert!(super::dense_item(&dense));
        let tiny = "\npub fn get() -> i32 { 1 }".repeat(100_000);
        assert!(!super::large_codegen_unit(&tiny));
        assert!(!super::large_codegen_unit("fn main() {}"));
    }

    #[test]
    fn compact_profile_limits_large_object_initializers_per_function() {
        let write = format!(
            "native_value_set(object.clone(), key, value);{}",
            " ".repeat(100)
        );
        let init = format!("\npub fn init() {{ {} }}", write.repeat(3_100));
        assert!(super::dense_item(&init));
        let small = format!("\npub fn init() {{ {} }}", write.repeat(100));
        assert!(!super::dense_item(&small));
        assert!(!super::large_codegen_unit(&small.repeat(31)));
    }

    #[test]
    fn shared_impls_are_counted_independently() {
        let mut source = String::from("fn get<T>(v:T)->T { v }\n");
        for i in 0..1000 {
            source.push_str(&format!(
                "impl Trace for R{i} {{ fn trace(&self) {{ match 0 {{ 0=>(), 1=>(), 2=>(), _=>() }} {} }} }}\n",
                " ".repeat(420)
            ));
        }
        source.push_str("fn main() { get(0); }");
        let plan = super::split::partition(&source, 1_000_000, &[], true).unwrap();
        assert!(plan.dense_units.is_empty());
        let writes = "literal_entries.push((key, value));".repeat(12_000);
        let source = format!("fn init() {{ {writes} }} fn main() {{ init() }}");
        let plan = super::split::partition(&source, 1_000_000, &[], true).unwrap();
        assert_eq!(plan.dense_units.into_iter().collect::<Vec<_>>(), [1]);
    }
}
