//! Per-entry translation cache. The portable IR is deliberately not used
//! to reconstruct a Module: it omits native-only metadata. Reuse the checked
//! IR sidecar and its exact Rust translation together on a clean graph.
//! On a changed graph, recheck it, then compare the full emitter inputs.
mod bodies;
pub(crate) mod inputs;
pub(crate) mod semantics;
pub(crate) use bodies::Bodies;

use crate::{crates::Stage, ir::Module};
use inputs::Inputs;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) fn tracing() -> bool {
    std::env::var("JS_RUST_TRACE_PHASES").is_ok_and(|s| s == "1")
}

fn log(message: impl std::fmt::Display) {
    if tracing() {
        eprintln!("js-rust: translation cache {message}");
    }
}

fn digest(path: &Path) -> io::Result<String> {
    let mut hash = blake3::Hasher::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().to_hex().to_string())
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    key: String,
    analysis: Inputs,
    emission: Inputs,
    ir: String,
    native: String,
    rust: String,
    stage: Stage,
    bodies: bodies::Index,
}

pub struct Cache {
    root: PathBuf,
    _lock: fs::File,
    old: Option<Manifest>,
    scratch: Option<PathBuf>,
}

pub struct Translation {
    pub ir: Option<NamedTempFile>,
    pub rust: NamedTempFile,
    pub stage: Stage,
}

pub struct Settings<'a> {
    pub entry: &'a Path,
    pub rust_only: bool,
    pub project: Option<&'a Path>,
    pub chunks: Option<usize>,
    pub defaults: &'a BTreeMap<String, String>,
}

// Keep the manifest bounded and checksum it along with the ownership ranges.
// It is the last file committed. Interrupted writes are safe misses.
fn load<T: serde::de::DeserializeOwned>(root: &Path) -> Option<T> {
    let path = root.join("manifest.json");
    if fs::metadata(&path).ok()?.len() > 128 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let (sum, body) = bytes.split_at_checked(64)?;
    if blake3::hash(body).to_hex().as_bytes() != sum {
        return None;
    }
    serde_json::from_slice(body).ok()
}

fn write_manifest(root: &Path, manifest: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(manifest)?;
    let mut temp = NamedTempFile::new_in(root)?;
    temp.write_all(blake3::hash(&bytes).to_hex().as_bytes())?;
    temp.write_all(&bytes)?;
    temp.persist(root.join("manifest.json"))?;
    Ok(())
}

fn disabled() -> bool {
    std::env::var_os("JS_RUST_TRANSLATION_CACHE").is_some_and(|s| s == "0")
        || std::env::vars_os().any(|(name, _)| {
            name.to_string_lossy().starts_with("JS_RUST_TRACE_") && name != "JS_RUST_TRACE_PHASES"
        })
}

fn lock_entry(settings: Settings<'_>, work: &Path, mode: &[u8]) -> io::Result<(PathBuf, fs::File)> {
    let mut hasher = blake3::Hasher::new();
    let mut field = |value: &std::ffi::OsStr| {
        let bytes = value.as_encoded_bytes();
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    field(digest(&std::env::current_exe()?)?.as_ref());
    field(settings.entry.as_os_str());
    field(settings.project.map(Path::as_os_str).unwrap_or_default());
    field(std::env::current_dir()?.as_os_str());
    field(work.parent().unwrap_or(work).as_os_str());
    for name in [
        "JS_RUST_TYPESCRIPT_LIB",
        "JS_RUST_LAZY_COMMONJS_SOURCE_LIMIT",
    ] {
        let value = std::env::var_os(name);
        field(if value.is_some() {
            "set".as_ref()
        } else {
            "unset".as_ref()
        });
        field(&value.unwrap_or_default());
    }
    let options = serde_json::to_vec(&(settings.rust_only, settings.chunks, settings.defaults))?;
    hasher.update(&options);
    hasher.update(mode);
    let root = crate::native_target()
        .join("translation-v1")
        .join(&hasher.finalize().to_hex()[..40]);
    fs::create_dir_all(&root)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("entry.lock"))?;
    lock.lock()?;
    Ok((root, lock))
}

#[derive(Serialize, Deserialize)]
struct RewriteManifest {
    key: String,
    analysis: Inputs,
    output: crate::frontend::rewrite::Output,
}

pub(crate) fn rewrite(
    entry: &Path,
    work: &Path,
    project: Option<&Path>,
    single: bool,
) -> Result<crate::frontend::rewrite::Output, String> {
    let translate = || crate::frontend::rewrite::translate(entry, work, project, single);
    if disabled() {
        log("disabled");
        return translate();
    }
    let settings = Settings {
        entry,
        project,
        rust_only: true,
        chunks: None,
        defaults: &BTreeMap::new(),
    };
    let mode: &[u8] = if single {
        b"rewrite-file"
    } else {
        b"rewrite-tree"
    };
    let (root, _lock) = match lock_entry(settings, work, mode) {
        Ok(entry) => entry,
        Err(e) => {
            log(format_args!("unavailable: {e}"));
            return translate();
        }
    };
    let key = root.file_name().unwrap().to_string_lossy().into_owned();
    let mut previous = None;
    if let Some(old) = load::<RewriteManifest>(&root).filter(|m| m.key == key) {
        if old.analysis.valid(None, &[]) {
            log("rewrite analysis=hit rust=hit");
            return Ok(old.output);
        }
        previous = old.analysis.semantics;
    }
    log("rewrite analysis=miss rust=miss");
    inputs::start(work, None);
    inputs::previous(previous);
    let output = translate();
    let analysis = inputs::finish();
    let manifest = RewriteManifest {
        key,
        analysis,
        output: output?,
    };
    if manifest.analysis.valid(None, &[])
        && let Err(e) = write_manifest(&root, &manifest)
    {
        log(format_args!("rewrite write skipped: {e}"));
    }
    Ok(manifest.output)
}

impl Cache {
    pub fn open(settings: Settings<'_>, work: &Path, scratch: Option<&Path>) -> Option<Self> {
        if disabled() {
            log("disabled");
            return None;
        }
        let result = Self::try_open(settings, work, scratch);
        if let Err(e) = &result {
            log(format_args!("unavailable: {e}"));
        }
        result.ok()
    }

    fn try_open(settings: Settings<'_>, work: &Path, scratch: Option<&Path>) -> io::Result<Self> {
        let (root, lock) = lock_entry(settings, work, b"")?;
        let mut old = load::<Manifest>(&root)
            .filter(|m| Some(m.key.as_str()) == root.file_name().and_then(|n| n.to_str()));
        inputs::start(work, scratch);
        inputs::previous(old.as_mut().and_then(|m| m.analysis.semantics.take()));
        Ok(Self {
            root,
            _lock: lock,
            old,
            scratch: scratch.map(PathBuf::from),
        })
    }

    fn restore(&self, name: &str, expected: &str, parent: &Path) -> Option<NamedTempFile> {
        let mut file = NamedTempFile::new_in(parent).ok()?;
        fs::copy(self.root.join(name), file.path()).ok()?;
        if digest(file.path()).ok()?.as_str() != expected {
            return None;
        }
        file.flush().ok()?;
        Some(file)
    }

    pub fn hit(&mut self, parent: &Path, rust_only: bool) -> Option<Translation> {
        let old = self.old.as_ref()?;
        if !old.analysis.valid(self.scratch.as_deref(), &[])
            || !old.emission.valid(self.scratch.as_deref(), &[])
        {
            return None;
        }
        let ir = if rust_only {
            None
        } else {
            Some(self.restore("module.ir.json", &old.ir, parent)?)
        };
        let rust = self.restore("program.rs", &old.rust, parent)?;
        log(format_args!(
            "analysis=hit rust=hit probes={}",
            old.analysis.len() + old.emission.len()
        ));
        inputs::finish();
        Some(Translation {
            ir,
            rust,
            stage: self.old.take()?.stage,
        })
    }

    fn store(&self, manifest: &Manifest, ir: Option<&Path>, rust: &Path) -> io::Result<()> {
        let staged = ir.into_iter().chain([rust]).collect::<Vec<_>>();
        if !manifest.analysis.valid(self.scratch.as_deref(), &staged)
            || !manifest.emission.valid(self.scratch.as_deref(), &staged)
        {
            log("unstable inputs, skipped write");
            return Ok(());
        }
        for (from, name) in ir
            .map(|path| (path, "module.ir.json"))
            .into_iter()
            .chain([(rust, "program.rs")])
        {
            let temp = NamedTempFile::new_in(&self.root)?;
            fs::copy(from, temp.path())?;
            temp.persist(self.root.join(name))?;
        }
        write_manifest(&self.root, manifest)
    }

    pub fn after_analysis(
        mut self,
        module: Module,
        ir: Option<NamedTempFile>,
        parent: &Path,
        work: &Path,
        generate: impl FnOnce(Module, Option<&mut Bodies>) -> Result<(NamedTempFile, Stage), String>,
    ) -> Result<Translation, String> {
        let analysis = inputs::finish();
        let sidecar = ir.as_ref().map(|file| file.path());
        let ir_digest = if let Some(path) = sidecar {
            digest(path).map_err(|e| e.to_string())?
        } else {
            // Rust-only builds fingerprint the emitter inputs in a streaming
            // hash. They never allocate or publish a portable IR sidecar.
            let mut hash = blake3::Hasher::new();
            serde_json::to_writer(&mut hash, &module).map_err(|e| e.to_string())?;
            hash.finalize().to_hex().to_string()
        };
        let native = backend_metadata(&module);
        let reuse = self.old.as_ref().and_then(|old| {
            if old.ir != ir_digest
                || old.native != native
                || !old
                    .emission
                    .valid(self.scratch.as_deref(), sidecar.as_slice())
            {
                return None;
            }
            self.restore("program.rs", &old.rust, parent)
        });
        let (rust, stage, emission, bodies) = if let Some(file) = reuse {
            let old = self.old.take().expect("cached emission");
            log(format_args!(
                "analysis=miss rust=hit probes={}",
                analysis.len()
            ));
            (file, old.stage, old.emission, old.bodies)
        } else {
            log(format_args!(
                "analysis=miss rust=miss probes={}",
                analysis.len()
            ));
            let mut bodies = Bodies::new(self.old.take().map(|m| m.bodies), &self.root);
            inputs::start(work, self.scratch.as_deref());
            let output = generate(module, Some(&mut bodies));
            let emission = inputs::finish();
            let (file, stage) = output?;
            (file, stage, emission, bodies.into_index())
        };
        let manifest = Manifest {
            key: self
                .root
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            analysis,
            emission,
            ir: ir_digest,
            native,
            bodies,
            rust: digest(rust.path()).map_err(|e| e.to_string())?,
            stage,
        };
        if let Err(e) = self.store(&manifest, sidecar, rust.path()) {
            log(format_args!("write skipped: {e}"));
        }
        Ok(Translation {
            ir,
            rust,
            stage: manifest.stage,
        })
    }
}

// These two fields are skipped by the public IR serializer. Include them
// even when the public wire representation has not changed.
fn backend_metadata(module: &Module) -> String {
    let mut hash = blake3::Hasher::new();
    for f in &module.functions {
        hash.update(&[u8::from(f.rest)]);
    }
    for (key, meta) in &module.function_names {
        serde_json::to_writer(
            &mut hash,
            &(
                key,
                &meta.name,
                meta.length,
                meta.ordinary_prototype,
                &meta.source,
            ),
        )
        .unwrap();
    }
    hash.finalize().to_hex().to_string()
}
