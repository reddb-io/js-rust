// `fs` functions read as values: `{ readFileSync: fs.readFileSync }`,
// `promisify(fs[method])`, or a method called through an erased `require("fs")`.
// Their arguments are checked when they are called, as Node checks them.
fn native_fs_function(member: &str) -> Option<NativeValue> {
    let (name, _) = NATIVE_FS_FUNCTIONS.iter().find(|(name, _)| *name == member)?;
    Some(NativeValue::Host("fs", name))
}

fn native_fs_invalid(name: &str, expected: &str, value: &NativeValue) -> ! {
    let kind = if name.contains('.') { "property" } else { "argument" };
    runtime::throw_type_error_code(
        format!(
            "The \"{name}\" {kind} must be {expected}. Received {}",
            native_util_inherits_received(value)
        ),
        "ERR_INVALID_ARG_TYPE",
    )
}

fn native_fs_text(value: Option<&NativeValue>, name: &str) -> runtime::JsString {
    match value.unwrap_or(&NativeValue::Undefined) {
        NativeValue::String(path) => path.clone(),
        value if native_file_handle_bytes(value.clone()).is_some() => runtime::throw_error_code(
            format!("js-rust: an fs \"{name}\" argument given as bytes is not ported"),
            "JSR1031",
        ),
        value => native_fs_invalid(
            name,
            "of type string or an instance of Buffer or URL",
            value,
        ),
    }
}

fn native_fs_option(options: Option<&NativeValue>, name: &str) -> NativeValue {
    match options {
        Some(
            NativeValue::Undefined
            | NativeValue::Null
            | NativeValue::String(_)
            | NativeValue::Number(_)
            | NativeValue::Boolean(_),
        )
        | None => NativeValue::Undefined,
        Some(options) => native_value_get(options.clone(), runtime::string(name)),
    }
}

/// The encoding an options argument names: a string, or its `encoding`.
fn native_fs_encoding(options: Option<&NativeValue>) -> Option<runtime::JsString> {
    let encoding = match options {
        Some(encoding @ NativeValue::String(_)) => encoding.clone(),
        options => native_fs_option(options, "encoding"),
    };
    match encoding {
        NativeValue::Undefined | NativeValue::Null => None,
        NativeValue::String(encoding) => {
            let known = runtime::buffer_is_encoding(&encoding) || encoding == "buffer";
            if !known {
                runtime::throw_type_error_code(
                    format!(
                        "The argument 'encoding' is invalid encoding. Received {}",
                        runtime::assert_inspect_string(&encoding.to_utf8_lossy())
                    ),
                    "ERR_INVALID_ARG_VALUE",
                );
            }
            (encoding != "buffer").then_some(encoding)
        }
        value => native_fs_invalid("options.encoding", "of type string", &value),
    }
}

fn native_fs_mode(value: &NativeValue, default: f64) -> f64 {
    match value {
        NativeValue::Number(mode) => *mode,
        NativeValue::String(mode) => {
            u32::from_str_radix(&mode.to_utf8_lossy(), 8).map_or(default, f64::from)
        }
        _ => default,
    }
}

/// `writeFile`/`appendFile(file, data[, options])`.
fn native_fs_write_whole(args: &[NativeValue], append: bool) {
    let options = args.get(2);
    let encoding = native_fs_encoding(options).unwrap_or_else(|| runtime::string("utf8"));
    let bytes = match args.get(1).unwrap_or(&NativeValue::Undefined) {
        NativeValue::String(text) => runtime::buffer_from_string(text, &encoding),
        value => native_file_handle_bytes(value.clone()).unwrap_or_else(|| {
            native_fs_invalid(
                "data",
                "of type string or an instance of Buffer, TypedArray, or DataView",
                value,
            )
        }),
    };
    let mode = native_fs_mode(&native_fs_option(options, "mode"), 438.0);
    let flag = match native_fs_option(options, "flag") {
        NativeValue::String(flag) => flag.to_utf8_lossy().to_string(),
        _ => (if append { "a" } else { "w" }).into(),
    };
    let length = runtime::bytes_len(&bytes);
    if let Some(NativeValue::Number(fd)) = args.first() {
        runtime::fs_write_sync(*fd, &bytes, 0.0, length, f64::NAN);
        return;
    }
    let path = native_fs_text(args.first(), "path");
    match flag.as_str() {
        "w" => runtime::fs_write_file_bytes_mode(&path, &bytes, mode),
        "wx" => runtime::fs_write_file_bytes_exclusive_mode(&path, &bytes, mode),
        flag => {
            let fd = runtime::fs_open_mode(&path, &runtime::string(flag), mode);
            runtime::fs_write_sync(fd, &bytes, 0.0, length, f64::NAN);
            runtime::fs_close(fd);
        }
    }
}

thread_local! { static NATIVE_DIRENT: std::cell::RefCell<Option<(runtime::JsSymbol, NativeValue)>> = const { std::cell::RefCell::new(None) }; }

const NATIVE_DIRENT_METHODS: [(&str, f64); 7] = [
    ("isDirectory", 2.0),
    ("isFile", 1.0),
    ("isBlockDevice", 7.0),
    ("isCharacterDevice", 6.0),
    ("isSymbolicLink", 3.0),
    ("isFIFO", 4.0),
    ("isSocket", 5.0),
];

/// The symbol a directory entry keeps its type under, and the prototype.
fn native_dirent_class() -> (runtime::JsSymbol, NativeValue) {
    if let Some(class) = NATIVE_DIRENT.with(|slot| slot.borrow().clone()) {
        return class;
    }
    let prototype = native_literal_object(Vec::new());
    let class = (runtime::symbol_new(&runtime::string("type")), prototype.clone());
    NATIVE_DIRENT.with(|slot| *slot.borrow_mut() = Some(class.clone()));
    let methods = NATIVE_DIRENT_METHODS.map(|(name, _)| (name, NativeValue::Host("Dirent", name)));
    for (name, value) in [("constructor", NativeValue::Host("fs", "Dirent"))].into_iter().chain(methods) {
        native_define_ordinary_data_descriptor(&prototype, &runtime::string(name), runtime::DataDescriptor {
            value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    class
}

fn native_dirent_is(name: &str, receiver: &NativeValue) -> NativeValue {
    let own = native_value_symbol_get(receiver.clone(), native_dirent_class().0);
    let kind = NATIVE_DIRENT_METHODS.iter().find(|(method, _)| *method == name).map(|(_, kind)| *kind);
    NativeValue::Boolean(matches!(own, NativeValue::Number(own) if Some(own) == kind))
}

/// A directory entry as a value.
fn native_dirent(directory: &runtime::JsString, entry: &runtime::FsDirent) -> NativeValue {
    let (symbol, prototype) = native_dirent_class();
    let value = native_literal_object(vec![
        (runtime::string("name"), NativeValue::String(runtime::fs_dirent_name(entry))),
        (runtime::string("parentPath"), NativeValue::String(directory.clone())),
    ]);
    native_value_symbol_set(value.clone(), symbol, NativeValue::Number(entry.kind));
    native_set_object_prototype(value, prototype)
}

/// The entries of a directory with their types, or of the whole tree below it.
fn native_fs_entries(root: &runtime::JsString, types: bool, recursive: bool) -> NativeValue {
    let join = |parent: &runtime::JsString, name: &runtime::JsString| {
        runtime::path_join(&runtime::array_new(vec![parent.clone(), name.clone()]))
    };
    let mut found = Vec::new();
    let mut pending = std::collections::VecDeque::from([(root.clone(), None)]);
    while let Some((directory, prefix)) = pending.pop_front() {
        for entry in runtime::fs_readdir_types(&directory) {
            let name = runtime::fs_dirent_name(&entry);
            let path = join(&directory, &name);
            let below = prefix.as_ref().map_or_else(|| name.clone(), |prefix| join(prefix, &name));
            let descends = if types {
                runtime::fs_dirent_is_directory(&entry)
            } else {
                runtime::fs_dirent_is_directory(&entry)
                    || (runtime::fs_dirent_is_symlink(&entry)
                        && runtime::fs_stat_sync_no_entry(&path, true)
                            .is_some_and(|stats| runtime::stats_is_directory(&stats)))
            };
            if recursive && descends {
                pending.push_back((path, Some(below.clone())));
            }
            if !types {
                found.push(NativeValue::String(below));
                continue;
            }
            found.push(native_dirent(&directory, &entry));
        }
    }
    NativeValue::Array(runtime::array_new(found))
}

fn native_fs_unported(operation: &str, detail: &str) -> ! {
    runtime::throw_error_code(
        format!("js-rust: fs.{operation} {detail} is not ported"),
        "JSR1031",
    )
}

/// The results of one operation, in the order a completion callback receives
/// them. The synchronous form returns the first.
fn native_fs_value_operation(operation: &str, args: &[NativeValue]) -> Vec<NativeValue> {
    let truthy = |value: NativeValue| native_value_test(&value, "truthy");
    let path = |index: usize, name: &str| native_fs_text(args.get(index), name);
    let text = |value: runtime::JsString| vec![NativeValue::String(value)];
    match operation {
        "access" => {
            let mode = native_fs_mode(args.get(1).unwrap_or(&NativeValue::Undefined), 0.0);
            runtime::fs_access(&path(0, "path"), mode);
        }
        "appendFile" => native_fs_write_whole(args, true),
        "writeFile" => native_fs_write_whole(args, false),
        "chmod" => {
            let mode = native_fs_mode(args.get(1).unwrap_or(&NativeValue::Undefined), 0.0);
            runtime::fs_chmod(&path(0, "path"), mode);
        }
        "copyFile" => {
            let mode = args.get(2).unwrap_or(&NativeValue::Undefined);
            let (from, to) = (path(0, "src"), path(1, "dest"));
            // COPYFILE_EXCL; the other flags only ask for a faster clone.
            if native_fs_mode(mode, 0.0) as u32 & 1 != 0 && runtime::fs_exists(&to) {
                native_fs_unported(operation, "with COPYFILE_EXCL on an existing file");
            }
            runtime::fs_copy_file(&from, &to);
        }
        "link" => runtime::fs_link(&path(0, "existingPath"), &path(1, "newPath")),
        "mkdtemp" => return text(runtime::fs_mkdtemp(&path(0, "prefix"))),
        "chown" => {
            let owner = |index: usize, name: &str| native_fs_number(args.get(index), name);
            runtime::fs_chown(&path(0, "path"), owner(1, "uid"), owner(2, "gid"));
        }
        "opendir" => return vec![native_dir_open(path(0, "path"))],
        "readdir" => {
            let options = args.get(1);
            native_fs_encoding(options);
            let types = truthy(native_fs_option(options, "withFileTypes"));
            let recursive = truthy(native_fs_option(options, "recursive"));
            if types || recursive {
                return vec![native_fs_entries(&path(0, "path"), types, recursive)];
            }
            let names = runtime::array_values(&runtime::fs_readdir(&path(0, "path")));
            return vec![NativeValue::Array(runtime::array_new(
                names.into_iter().map(NativeValue::String).collect(),
            ))];
        }
        "readlink" => return text(runtime::fs_readlink(&path(0, "path"))),
        "realpath" => return text(runtime::fs_realpath(&path(0, "path"))),
        "rename" => runtime::fs_rename(&path(0, "oldPath"), &path(1, "newPath")),
        "rm" => {
            let recursive = truthy(native_fs_option(args.get(1), "recursive"));
            let force = truthy(native_fs_option(args.get(1), "force"));
            runtime::fs_rm_options(&path(0, "path"), recursive, force);
        }
        "rmdir" => runtime::fs_rmdir(&path(0, "path")),
        "symlink" => {
            let kind = match args.get(2) {
                Some(NativeValue::String(kind)) => kind.clone(),
                _ => runtime::string("file"),
            };
            runtime::fs_symlink(&path(0, "target"), &path(1, "path"), &kind);
        }
        "truncate" => {
            let length = native_fs_mode(args.get(1).unwrap_or(&NativeValue::Undefined), 0.0);
            runtime::fs_truncate(&path(0, "path"), length);
        }
        "unlink" => runtime::fs_unlink(&path(0, "path")),
        "fstat" => {
            let fd = native_fs_number(args.first(), "fd");
            return vec![native_box_stats_value(runtime::fs_fstat(fd))];
        }
        _ => native_fs_unported(operation, "used as a function value"),
    }
    vec![]
}

fn native_fs_value_call(name: &'static str, mut args: Vec<NativeValue>) -> NativeValue {
    match name {
        "createReadStream" => return native_file_stream("ReadStream", args),
        "createWriteStream" => return native_file_stream("WriteStream", args),
        _ => {}
    }
    if name == "exists" {
        let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
        if !native_value_is_function(&callback) {
            native_fs_invalid("cb", "of type function", &callback);
        }
        let found = NativeValue::Boolean(
            matches!(args.first(), Some(NativeValue::String(path)) if runtime::fs_exists(path)),
        );
        runtime::async_work(|| (), move |_| {
            native_value_call(callback, vec![found], "callback");
        });
        return NativeValue::Undefined;
    }
    let Some(operation) = name.strip_suffix("Sync") else {
        let callback = args.last().unwrap_or(&NativeValue::Undefined);
        if !native_value_is_function(callback) {
            native_fs_invalid("cb", "of type function", callback);
        }
        // A missing path is reported before the operation starts.
        if matches!(operation_paths(name), 1..) {
            native_fs_text(args.first(), "path");
        }
        return native_fs_node_call(name, args);
    };
    match operation {
        "exists" => NativeValue::Boolean(
            matches!(args.first(), Some(NativeValue::String(path)) if runtime::fs_exists(path)),
        ),
        "write" | "fsync" => native_fs_sync_call(name, args),
        "read" | "writev" => native_fs_operation(operation, &args).remove(0),
        "stat" | "lstat" => {
            let path = native_fs_text(args.first(), "path");
            let quiet = matches!(
                native_fs_option(args.get(1), "throwIfNoEntry"),
                NativeValue::Boolean(false)
            );
            if quiet {
                return runtime::fs_stat_sync_no_entry(&path, operation == "stat")
                    .map_or(NativeValue::Undefined, native_box_stats_value);
            }
            native_fs_operation(operation, &args).remove(0)
        }
        "readFile" if matches!(args.first(), Some(NativeValue::Number(_))) => {
            let fd = native_fs_number(args.first(), "fd");
            match native_fs_encoding(args.get(1)) {
                Some(encoding) => NativeValue::String(runtime::fs_read_fd(fd, &encoding)),
                None => {
                    let bytes = runtime::fs_read_fd_bytes(fd);
                    native_bytes_value(runtime::buffer_from_bytes(&bytes))
                }
            }
        }
        _ => {
            if operation_paths(operation) != 0 {
                native_fs_text(args.first(), "path");
            }
            if operation == "readFile" {
                native_fs_encoding(args.get(1));
            }
            args.truncate(4);
            let mut results = native_fs_operation(operation, &args);
            if results.is_empty() {
                NativeValue::Undefined
            } else {
                results.remove(0)
            }
        }
    }
}

/// Whether an operation starts with a `path` it validates by that name.
fn operation_paths(operation: &str) -> usize {
    usize::from(matches!(
        operation,
        "access" | "chmod" | "chown" | "lstat" | "mkdir" | "open" | "opendir" | "readFile" | "readdir" | "readlink"
            | "realpath" | "rm" | "rmdir" | "stat" | "unlink"
    ))
}
