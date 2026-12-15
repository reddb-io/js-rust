//! Record what resolution actually observed, including negative lookups.
//! A new file can change a binding without changing any previously read file.
use serde::{Deserialize, Serialize};
use source_frontend::frontend::vfs::{Entries, FileInfo, Fs, FsError, osvfs_fs};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
enum Op {
    File,
    Directory,
    Text,
    Entries,
    Stat,
    Realpath,
    Bytes,
    NativeFile,
    Canonical,
    Names,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Inputs {
    probes: BTreeMap<Op, BTreeMap<String, String>>,
    unstable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) semantics: Option<super::semantics::Snapshot>,
}

struct Recording {
    work: PathBuf,
    scratch: Option<PathBuf>,
    inputs: Inputs,
    previous: Option<super::semantics::Snapshot>,
}

thread_local! {
    // The compiler host is Rc-based and runs on the single frontend worker.
    static ACTIVE: RefCell<Option<Recording>> = const {RefCell::new(None)};
}

pub(super) fn start(work: &Path, scratch: Option<&Path>) {
    ACTIVE.set(Some(Recording {
        work: work.into(),
        scratch: scratch.map(PathBuf::from),
        inputs: Inputs::default(),
        previous: None,
    }));
}

pub(super) fn finish() -> Inputs {
    ACTIVE.take().expect("active input recording").inputs
}

pub(super) fn previous(snapshot: Option<super::semantics::Snapshot>) {
    ACTIVE.with_borrow_mut(|r| {
        if let Some(r) = r {
            r.previous = snapshot;
        }
    });
}

pub(super) fn active() -> bool {
    ACTIVE.with_borrow(Option::is_some)
}

// Include every observed resolution and configuration input. Only the text
// of modules with a separate version and dependency record may vary.
pub(super) fn context(modules: &std::collections::BTreeSet<String>) -> Option<String> {
    ACTIVE.with_borrow(|recording| {
        let inputs = &recording.as_ref()?.inputs;
        if inputs.unstable {
            return None;
        }
        let mut hash = blake3::Hasher::new();
        for (&op, paths) in &inputs.probes {
            for (path, value) in paths {
                if op == Op::Text && modules.contains(path.as_str()) {
                    continue;
                }
                serde_json::to_writer(&mut hash, &(op, path, value)).ok()?;
            }
        }
        Some(hash.finalize().to_hex().to_string())
    })
}

pub(super) fn exchange<T>(
    snapshot: super::semantics::Snapshot,
    compare: impl FnOnce(&super::semantics::Snapshot, &super::semantics::Snapshot) -> Option<T>,
) -> Option<T> {
    ACTIVE.with_borrow_mut(|recording| {
        let recorder = recording.as_mut()?;
        let affected = recorder
            .previous
            .take()
            .and_then(|old| compare(&snapshot, &old));
        recorder.inputs.semantics = Some(snapshot);
        affected
    })
}

fn fingerprint(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn observe(op: Op, path: &Path, value: impl FnOnce() -> String) {
    ACTIVE.with_borrow_mut(|recording| {
        let Some(r) = recording else { return };
        // The compiler itself supplies the standalone config and prelude.
        if path.starts_with(&r.work) || r.scratch.as_ref().is_some_and(|dir| path.starts_with(dir))
        {
            return;
        }
        let Some(path) = path.to_str() else {
            r.inputs.unstable = true;
            return;
        };
        let observation = value();
        let values = r.inputs.probes.entry(op).or_default();
        if let Some(previous) = values.get(path) {
            r.inputs.unstable |= *previous != observation;
        } else {
            values.insert(path.to_owned(), observation);
        }
    });
}

fn names(path: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    let mut names = fs::read_dir(path)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

fn result<T>(r: &io::Result<T>, f: impl FnOnce(&T) -> String) -> String {
    match r {
        Ok(v) => f(v),
        Err(e) => format!("error:{:?}", e.kind()),
    }
}

pub(crate) fn directory_names(path: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    let value = names(path);
    observe(Op::Names, path, || {
        result(&value, |v| fingerprint(format!("{v:?}").as_bytes()))
    });
    value
}

pub(crate) fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let path = path.as_ref();
    let value = fs::read(path);
    observe(Op::Bytes, path, || {
        result(&value, |bytes| fingerprint(bytes))
    });
    value
}

pub(crate) fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub(crate) fn is_file(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    let value = path.is_file();
    observe(Op::NativeFile, path, || value.to_string());
    value
}

pub(crate) fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let path = path.as_ref();
    let value = fs::canonicalize(path);
    observe(Op::Canonical, path, || {
        result(&value, |p| fingerprint(p.as_os_str().as_encoded_bytes()))
    });
    value
}

fn text_digest((text, ok): &(String, bool)) -> String {
    if *ok {
        fingerprint(text.as_bytes())
    } else {
        "missing".into()
    }
}

fn entries_digest(
    entries: &Entries,
    path: &Path,
    scratch: Option<&Path>,
    staged: &[&Path],
) -> String {
    let mut files = entries.files.clone();
    let mut dirs = entries.directories.clone();
    let links = entries
        .symlinks
        .as_ref()
        .map(|v| v.iter().collect::<std::collections::BTreeSet<_>>());
    if let Some(scratch) = scratch
        && scratch.parent() == Some(path)
    {
        dirs.retain(|name| Some(std::ffi::OsStr::new(name)) != scratch.file_name());
    }
    // During publication the temporary sidecars may share a directory with
    // tsconfig glob roots. Only hide our own transient files, never a glob.
    for file in staged {
        if file.parent() == Some(path) {
            files.retain(|name| Some(std::ffi::OsStr::new(name)) != file.file_name());
        }
    }
    files.sort();
    dirs.sort();
    fingerprint(&serde_json::to_vec(&(files, dirs, links)).expect("UTF-8 directory entries"))
}

impl Inputs {
    pub(super) fn len(&self) -> usize {
        self.probes.values().map(|p| p.len()).sum()
    }

    pub(super) fn valid(&self, scratch: Option<&Path>, staged: &[&Path]) -> bool {
        if self.unstable {
            return false;
        }
        let host = osvfs_fs();
        for (&op, paths) in &self.probes {
            for (path, expected) in paths {
                let p = Path::new(path);
                let actual = match op {
                    Op::File => host.file_exists(path).to_string(),
                    Op::Directory => host.directory_exists(path).to_string(),
                    Op::Text => text_digest(&host.read_file(path)),
                    Op::Entries => {
                        entries_digest(&host.get_accessible_entries(path), p, scratch, staged)
                    }
                    Op::Stat => format!("{:?}", host.stat(path)),
                    Op::Realpath => host.realpath(path),
                    Op::Bytes => result(&fs::read(p), |bytes| fingerprint(bytes)),
                    Op::NativeFile => p.is_file().to_string(),
                    Op::Canonical => result(&fs::canonicalize(p), |v| {
                        fingerprint(v.as_os_str().as_encoded_bytes())
                    }),
                    Op::Names => result(&names(p), |v| fingerprint(format!("{v:?}").as_bytes())),
                };
                if &actual != expected {
                    if super::tracing() {
                        eprintln!("js-rust: cache input changed {op:?} {path}");
                    }
                    return false;
                }
            }
        }
        true
    }
}

struct ObservedFs(Rc<dyn Fs>);

pub(crate) fn wrap(inner: Rc<dyn Fs>) -> Rc<dyn Fs> {
    if ACTIVE.with_borrow(Option::is_some) {
        Rc::new(ObservedFs(inner))
    } else {
        inner
    }
}

impl Fs for ObservedFs {
    fn use_case_sensitive_file_names(&self) -> bool {
        self.0.use_case_sensitive_file_names()
    }
    fn file_exists(&self, path: &str) -> bool {
        let exists = self.0.file_exists(path);
        observe(Op::File, Path::new(path), || exists.to_string());
        exists
    }
    fn directory_exists(&self, path: &str) -> bool {
        let exists = self.0.directory_exists(path);
        observe(Op::Directory, Path::new(path), || exists.to_string());
        exists
    }
    fn read_file(&self, path: &str) -> (String, bool) {
        let content = self.0.read_file(path);
        observe(Op::Text, Path::new(path), || text_digest(&content));
        content
    }
    fn get_accessible_entries(&self, path: &str) -> Entries {
        let entries = self.0.get_accessible_entries(path);
        let scratch = ACTIVE.with_borrow(|r| r.as_ref().and_then(|r| r.scratch.clone()));
        observe(Op::Entries, Path::new(path), || {
            entries_digest(&entries, Path::new(path), scratch.as_deref(), &[])
        });
        entries
    }
    fn stat(&self, path: &str) -> Option<FileInfo> {
        let info = self.0.stat(path);
        observe(Op::Stat, Path::new(path), || format!("{info:?}"));
        info
    }
    fn realpath(&self, path: &str) -> String {
        let actual = self.0.realpath(path);
        observe(Op::Realpath, Path::new(path), || actual.clone());
        actual
    }
    fn write_file(&self, path: &str, data: &str) -> Result<(), FsError> {
        self.0.write_file(path, data)
    }
    fn append_file(&self, path: &str, data: &str) -> Result<(), FsError> {
        self.0.append_file(path, data)
    }
    fn remove(&self, path: &str) -> Result<(), FsError> {
        self.0.remove(path)
    }
    fn chtimes(
        &self,
        path: &str,
        atime: Option<SystemTime>,
        mtime: Option<SystemTime>,
    ) -> Result<(), FsError> {
        self.0.chtimes(path, atime, mtime)
    }
}
