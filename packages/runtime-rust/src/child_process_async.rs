type ChildTrace = Rc<dyn for<'a> Fn(&mut Tracer<'a>)>;

struct ChildSpawnListener {
    invoke: Rc<dyn Fn()>,
    trace: ChildTrace,
}

struct ChildExitListener {
    invoke: Rc<dyn Fn(Option<f64>, Option<JsString>)>,
    trace: ChildTrace,
}

struct ChildErrorListener {
    invoke: Rc<dyn Fn(JsError)>,
    trace: ChildTrace,
}

// Each process owns its JS stream wrappers, including any properties
// attached by the caller. Keep their GC edges visible across callbacks.
trait ChildPipeValue: Trace {
    fn pipe_any(&self) -> &dyn Any;
}

impl<T: Trace + 'static> ChildPipeValue for T {
    fn pipe_any(&self) -> &dyn Any {
        self
    }
}

pub struct ChildData {
    process: Option<std::process::Child>,
    spawn_error: Option<JsError>,
    spawn_errno: Option<i32>,
    pid: Option<u32>,
    exit_code: Option<f64>,
    signal_code: Option<JsString>,
    bun_exited: Option<JsPromise<f64>>,
    bun_exit_code: Option<f64>,
    killed: bool,
    #[cfg(windows)]
    windows_exit_signal: Option<JsString>,
    settled: bool,
    referenced: bool,
    pipe_values: [Option<Box<dyn ChildPipeValue>>; 3],
    stdin: Option<JsChildWriter>,
    stdout: Option<JsChildStream>,
    stderr: Option<JsChildStream>,
    ipc: Option<JsChildIpc>,
    pending_exit: Option<(Option<f64>, Option<JsString>)>,
    // Present only between successful process creation and its spawn tick.
    spawn_listeners: Option<Vec<ChildSpawnListener>>,
    exit_listeners: Vec<ChildExitListener>,
    close_listeners: Vec<ChildExitListener>,
    error_listeners: Vec<ChildErrorListener>,
    /// Program-declared properties hung on the handle (`child.exited = promise` over `ChildProcess & { exited: … }`):
    /// typed at each site, stored type-erased and read back with the site's own type.
    ext: std::collections::HashMap<String, Rc<dyn Any>>,
}

impl Trace for ChildData {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(promise) = &self.bun_exited {
            tracer.edge(promise);
        }
        for value in self.pipe_values.iter().flatten() {
            value.trace(tracer);
        }
        if let Some(listeners) = &self.spawn_listeners {
            for listener in listeners {
                (listener.trace)(tracer);
            }
        }
        for listener in &self.exit_listeners {
            (listener.trace)(tracer);
        }
        for listener in &self.close_listeners {
            (listener.trace)(tracer);
        }
        for listener in &self.error_listeners {
            (listener.trace)(tracer);
        }
        if let Some(stream) = &self.stdout {
            tracer.edge(stream);
        }
        if let Some(writer) = &self.stdin {
            tracer.edge(writer);
        }
        if let Some(stream) = &self.stderr {
            tracer.edge(stream);
        }
        if let Some(ipc) = &self.ipc {
            tracer.edge(ipc);
        }
    }
}

impl ClearEdges for ChildData {
    fn clear_edges(&mut self) {
        self.pipe_values = [None, None, None];
        self.spawn_listeners = None;
        self.exit_listeners.clear();
        self.close_listeners.clear();
        self.error_listeners.clear();
        self.spawn_error = None;
        self.signal_code = None;
        self.spawn_errno = None;
        self.bun_exited = None;
        self.process = None;
        self.stdin = None;
        self.stdout = None;
        self.stderr = None;
        self.ipc = None;
        self.pending_exit = None;
        #[cfg(windows)]
        {
            self.windows_exit_signal = None;
        }
        self.settled = true;
        self.referenced = false;
    }
}

pub type JsChild = Gc<ChildData>;

thread_local! {
    static ASYNC_CHILDREN: RefCell<Vec<JsChild>> = const { RefCell::new(Vec::new()) };
}

pub fn child_spawn(command: &JsString, arguments: &JsArray<JsString>) -> JsChild {
    child_spawn_options(
        command,
        arguments,
        3.0,
        3.0,
        3.0,
        0.0,
        0.0,
        false,
        false,
        &array_new(Vec::new()),
        &string(""),
    )
}

#[cfg(unix)]
fn detached_launcher() -> Option<&'static str> {
    ["/usr/bin/setsid", "/bin/setsid"]
        .into_iter()
        .find(|launcher| std::path::Path::new(launcher).is_file())
}

#[cfg(unix)]
fn detached_program(command: &JsString, cwd: &JsString) -> std::io::Result<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let command_path = std::path::Path::new(command.to_utf8_lossy());
    let candidates: Vec<std::path::PathBuf> = if command_path.components().count() > 1 {
        let candidate = if command_path.is_absolute() || cwd.is_empty() {
            command_path.to_path_buf()
        } else {
            std::path::Path::new(cwd.to_utf8_lossy()).join(command_path)
        };
        vec![candidate]
    } else {
        let path = process_env_get(&string("PATH")).unwrap_or_else(|| string("/bin:/usr/bin"));
        std::env::split_paths(std::ffi::OsStr::new(path.to_utf8_lossy()))
            .map(|directory| directory.join(command_path))
            .collect()
    };
    let mut permission_denied = false;
    for candidate in candidates {
        let Ok(metadata) = std::fs::metadata(&candidate) else {
            continue;
        };
        if metadata.is_file() && metadata.permissions().mode() & 0o111 != 0 {
            return Ok(candidate);
        }
        permission_denied = true;
    }
    Err(std::io::Error::from_raw_os_error(if permission_denied {
        13
    } else {
        2
    }))
}

fn child_command(
    command: &JsString,
    arguments: &JsArray<JsString>,
    detached: bool,
    cwd: &JsString,
    shell: bool,
    verbatim: bool,
) -> std::io::Result<std::process::Command> {
    use std::process::Command;

    child_validate_self_invocation(command, arguments);

    if shell {
        if array_len(arguments) != 0.0 {
            throw_type_error("js-rust: shell spawn with argv is not ported".into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut shell = Command::new(
                std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into()),
            );
            shell.raw_arg(format!("/d /s /c \"{}\"", command.to_utf8_lossy()));
            let _ = verbatim;
            return Ok(shell);
        }
        #[cfg(not(windows))]
        {
            let mut shell = Command::new("/bin/sh");
            shell.arg("-c");
            shell.arg(command.to_utf8_lossy());
            let _ = verbatim;
            return Ok(shell);
        }
    }

    #[cfg(unix)]
    if let Some(launcher) = detached.then(detached_launcher).flatten() {
        let program = detached_program(command, cwd)?;
        let mut child_command = Command::new(launcher);
        child_command.arg(program);
        if is_self_reexec(command, arguments) {
            child_command.arg(SELF_REEXEC_MARKER);
        }
        arguments.with(|arguments| {
            child_command.args(
                arguments
                    .elements()
                    .iter()
                    .map(|value| value.to_utf8_lossy()),
            );
        });
        return Ok(child_command);
    }
    #[cfg(not(unix))]
    {
        let _ = detached;
        let _ = cwd;
    }

    let mut child_command = Command::new(command.to_utf8_lossy());
    if is_self_reexec(command, arguments) {
        child_command.arg(SELF_REEXEC_MARKER);
    }
    // `windowsVerbatimArguments` (cross-spawn's `.cmd` shims): Windows
    // receives the arguments without quoting or escaping. Other platforms
    // ignore the option, as Node does.
    #[cfg(windows)]
    if verbatim {
        use std::os::windows::process::CommandExt;
        arguments.with(|arguments| {
            for value in arguments.elements().iter() {
                child_command.raw_arg(value.to_utf8_lossy());
            }
        });
        return Ok(child_command);
    }
    #[cfg(not(windows))]
    let _ = verbatim;
    arguments.with(|arguments| {
        child_command.args(
            arguments
                .elements()
                .iter()
                .map(|value| value.to_utf8_lossy()),
        );
    });
    #[cfg(unix)]
    if detached {
        use std::os::unix::process::CommandExt;
        child_command.process_group(0);
    }
    Ok(child_command)
}

fn child_spawn_error(command: &JsString, error: std::io::Error) -> JsError {
    let code = fs_error_code(&error);
    JsError {
        identity: Rc::new(()),
        name: "Error".to_owned(),
        message: format!("spawn {command} {code}"),
        code: Some(code.to_owned()),
        cause: None,
        dom: None,
    }
}

fn child_register(
    command: &JsString,
    spawned: std::io::Result<std::process::Child>,
    stdin_piped: bool,
    stdout_piped: bool,
    stderr_piped: bool,
) -> JsChild {
    let (process, spawn_error, spawn_errno, pid, stdin, stdout, stderr) = match spawned {
        Ok(mut child) => {
            let pid = child.id();
            let stdin = stdin_piped.then(|| {
                child_writer_new(
                    child
                        .stdin
                        .take()
                        .expect("js-rust: missing piped child stdin"),
                )
            });
            let stdout = stdout_piped.then(|| {
                child_stream_new(ChildPipeReader::Stdout(
                    child
                        .stdout
                        .take()
                        .expect("js-rust: missing piped child stdout"),
                ))
            });
            let stderr = stderr_piped.then(|| {
                child_stream_new(ChildPipeReader::Stderr(
                    child
                        .stderr
                        .take()
                        .expect("js-rust: missing piped child stderr"),
                ))
            });
            (Some(child), None, None, Some(pid), stdin, stdout, stderr)
        }
        Err(error) => {
            let errno = error.raw_os_error();
            let stdin = stdin_piped.then(child_writer_husk);
            let stdout = stdout_piped.then(child_stream_husk);
            let stderr = stderr_piped.then(child_stream_husk);
            (
                None,
                Some(child_spawn_error(command, error)),
                errno,
                None,
                stdin,
                stdout,
                stderr,
            )
        }
    };
    let child = Gc::new(ChildData {
        process,
        spawn_error,
        spawn_errno,
        pid,
        exit_code: None,
        signal_code: None,
        bun_exited: None,
        bun_exit_code: None,
        killed: false,
        #[cfg(windows)]
        windows_exit_signal: None,
        settled: false,
        referenced: true,
        stdin,
        stdout,
        stderr,
        ipc: None,
        pending_exit: None,
        pipe_values: [None, None, None],
        spawn_listeners: pid.map(|_| Vec::new()),
        exit_listeners: Vec::new(),
        close_listeners: Vec::new(),
        error_listeners: Vec::new(),
        ext: std::collections::HashMap::new(),
    });
    ASYNC_CHILDREN.with(|children| children.borrow_mut().push(child.clone()));
    if pid.is_some() {
        // Queue at creation so user ticks queued after spawn() and the first
        // stream/exit poll see the event already delivered, even on fast exits.
        let child = child.clone();
        process_next_tick(Box::new(move || {
            // Close registration and release the borrow before invoking JS.
            let listeners = child.with_mut(|child| child.spawn_listeners.take());
            for listener in listeners.unwrap_or_default() {
                (listener.invoke)();
            }
        }));
    }
    child
}

fn child_stdio_from_fd(fd: f64) -> std::process::Stdio {
    let id =
        if fd.is_finite() && fd.fract() == 0.0 && fd >= i32::MIN as f64 && fd <= i32::MAX as f64 {
            fd as i32
        } else {
            throw_fs_fd_error("dup", "EBADF", "bad file descriptor")
        };
    OPEN_FILES.with(|files| {
        let files = files.borrow();
        let Some(file) = files.get(&id) else {
            throw_fs_fd_error("dup", "EBADF", "bad file descriptor")
        };
        std::process::Stdio::from(
            file.try_clone()
                .unwrap_or_else(|error| throw_fs_fd_io_error("dup", error)),
        )
    })
}

#[allow(clippy::too_many_arguments)]
pub fn child_spawn_options(
    command: &JsString,
    arguments: &JsArray<JsString>,
    stdin_mode: f64,
    stdout_mode: f64,
    stderr_mode: f64,
    stdout_fd: f64,
    stderr_fd: f64,
    detached: bool,
    has_env: bool,
    env_pairs: &JsArray<JsString>,
    cwd: &JsString,
) -> JsChild {
    child_spawn_configured(
        command,
        arguments,
        stdin_mode,
        stdout_mode,
        stderr_mode,
        stdout_fd,
        stderr_fd,
        detached,
        has_env,
        env_pairs,
        cwd,
        false,
        false,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn child_spawn_node_options(
    command: &JsString,
    arguments: &JsArray<JsString>,
    stdin_mode: f64,
    stdout_mode: f64,
    stderr_mode: f64,
    detached: bool,
    has_env: bool,
    env_pairs: &JsArray<JsString>,
    cwd: &JsString,
    windows_hide: bool,
    shell: bool,
    windows_verbatim: bool,
) -> JsChild {
    let child = child_spawn_configured(
        command,
        arguments,
        stdin_mode,
        stdout_mode,
        stderr_mode,
        0.0,
        0.0,
        detached,
        has_env,
        env_pairs,
        cwd,
        windows_hide,
        shell,
        windows_verbatim,
    );
    child_ext_set(&child, "spawnargs", array_values(arguments));
    child
}

/// The arguments `child_spawn_node_options` started the process with, which
/// the error of a command that does not start names.
pub fn child_spawn_arguments(child: &JsChild) -> Option<Vec<JsString>> {
    let arguments = child.with(|child| child.ext.get("spawnargs").cloned())?;
    arguments.downcast_ref::<Vec<JsString>>().cloned()
}

#[allow(clippy::too_many_arguments)]
fn child_spawn_configured(
    command: &JsString,
    arguments: &JsArray<JsString>,
    stdin_mode: f64,
    stdout_mode: f64,
    stderr_mode: f64,
    stdout_fd: f64,
    stderr_fd: f64,
    detached: bool,
    has_env: bool,
    env_pairs: &JsArray<JsString>,
    cwd: &JsString,
    windows_hide: bool,
    shell: bool,
    verbatim: bool,
) -> JsChild {
    use std::io::Write;
    use std::process::Stdio;

    let stdin_mode = to_int32(stdin_mode);
    let stdout_mode = to_int32(stdout_mode);
    let stderr_mode = to_int32(stderr_mode);
    if stdout_mode == 1 || stderr_mode == 1 {
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
    }
    let mut child_command = match child_command(command, arguments, detached, cwd, shell, verbatim) {
        Ok(child_command) => child_command,
        Err(error) => {
            return child_register(
                command,
                Err(error),
                stdin_mode == 3,
                stdout_mode == 3,
                stderr_mode == 3,
            );
        }
    };
    #[cfg(windows)]
    if windows_hide {
        use std::os::windows::process::CommandExt;
        child_command.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = windows_hide;
    child_configure_environment(&mut child_command, has_env.then_some(env_pairs));
    if !cwd.is_empty() {
        child_command.current_dir(cwd.to_utf8_lossy());
    }
    let (stdin, parent_stdin) = match stdin_mode {
        1 => (Stdio::inherit(), None),
        3 => match child_writer_stdio() {
            Ok(pair) => pair,
            Err(error) => {
                return child_register(
                    command,
                    Err(error),
                    true,
                    stdout_mode == 3,
                    stderr_mode == 3,
                );
            }
        },
        _ => (Stdio::null(), None),
    };
    child_command.stdin(stdin);
    child_command.stdout(match stdout_mode {
        1 => Stdio::inherit(),
        2 => child_stdio_from_fd(stdout_fd),
        3 => Stdio::piped(),
        _ => Stdio::null(),
    });
    child_command.stderr(match stderr_mode {
        1 => Stdio::inherit(),
        2 => child_stdio_from_fd(stderr_fd),
        3 => Stdio::piped(),
        _ => Stdio::null(),
    });

    child_register(
        command,
        child_command.spawn().map(|mut child| {
            if let Some(stdin) = parent_stdin {
                child.stdin = Some(stdin);
            }
            child
        }),
        stdin_mode == 3,
        stdout_mode == 3,
        stderr_mode == 3,
    )
}

pub fn child_exec_file(
    command: &JsString,
    arguments: &JsArray<JsString>,
    callback: Rc<dyn Fn(Option<JsError>, JsString, JsString)>,
    trace: ChildTrace,
) -> JsChild {
    let child = child_spawn_options(
        command,
        arguments,
        0.0,
        3.0,
        3.0,
        0.0,
        0.0,
        false,
        false,
        &array_new(Vec::new()),
        &string(""),
    );
    let stdout_bytes = Rc::new(RefCell::new(Vec::new()));
    let stderr_bytes = Rc::new(RefCell::new(Vec::new()));
    if let Some(stdout) = child_stdout(&child) {
        let output = stdout_bytes.clone();
        child_stream_on_data(
            &stdout,
            Rc::new(move |chunk| output.borrow_mut().extend(bytes_u8_values(&chunk))),
            Rc::new(|_| {}),
            false,
        );
    }
    if let Some(stderr) = child_stderr(&child) {
        let output = stderr_bytes.clone();
        child_stream_on_data(
            &stderr,
            Rc::new(move |chunk| output.borrow_mut().extend(bytes_u8_values(&chunk))),
            Rc::new(|_| {}),
            false,
        );
    }

    let called = Rc::new(std::cell::Cell::new(false));
    let error_called = called.clone();
    let error_callback = callback.clone();
    let error_trace = trace.clone();
    child_on_error(
        &child,
        Rc::new(move |error| {
            if !error_called.replace(true) {
                error_callback(Some(error), string(""), string(""));
            }
        }),
        Rc::new(move |tracer| error_trace(tracer)),
    );

    let display = arguments.with(|arguments| {
        let mut display = command.to_string();
        for argument in arguments.elements().iter() {
            display.push(' ');
            display.push_str(argument);
        }
        display
    });
    child_on_close(
        &child,
        Rc::new(move |code, _signal| {
            if called.replace(true) {
                return;
            }
            let stdout = JsString::from(String::from_utf8_lossy(&stdout_bytes.borrow()).as_ref());
            let stderr = JsString::from(String::from_utf8_lossy(&stderr_bytes.borrow()).as_ref());
            let error = (code != Some(0.0)).then(|| JsError {
                identity: Rc::new(()),
                name: "Error".to_owned(),
                message: format!("Command failed: {display}\n{stderr}"),
                code: None,
                cause: None,
                dom: None,
            });
            callback(error, stdout, stderr);
        }),
        trace,
    );
    child
}

pub fn child_ext_set<T: 'static>(child: &JsChild, name: &str, value: T) {
    let value: Rc<dyn Any> = Rc::new(value);
    child.with_mut(|child| {
        child.ext.insert(name.to_owned(), value);
    });
}

/// Reads a property the program assigned on the handle. JS answers `undefined` for one never assigned; the type the
/// site declared has no such arm, so an unassigned read is a program error (a `TypeError`-shaped throw).
pub fn child_ext_get<T: 'static + Clone>(child: &JsChild, name: &str) -> T {
    let found = child.with(|child| child.ext.get(name).cloned());
    match found.as_ref().and_then(|value| value.downcast_ref::<T>()) {
        Some(value) => value.clone(),
        None => panic!("js-rust: ChildProcess property '{name}' was read before it was assigned"),
    }
}

/// Preserve object identity across typed and dynamic reads of a Node pipe.
/// Construct the wrapper without holding a borrow of the process handle.
pub fn child_pipe_value<T: Trace + Clone + 'static>(
    child: &JsChild,
    fd: usize,
    make: impl FnOnce() -> T,
) -> T {
    if let Some(value) = child.with(|child| {
        child.pipe_values[fd]
            .as_deref()
            .and_then(|value| value.pipe_any().downcast_ref::<T>().cloned())
    }) {
        return value;
    }
    let value = make();
    child.with_mut(|child| child.pipe_values[fd] = Some(Box::new(value.clone())));
    value
}

pub fn child_stdin(child: &JsChild) -> Option<JsChildWriter> {
    child.with(|child| child.stdin.clone())
}

pub fn child_stdout(child: &JsChild) -> Option<JsChildStream> {
    child.with(|child| child.stdout.clone())
}

pub fn child_stderr(child: &JsChild) -> Option<JsChildStream> {
    child.with(|child| child.stderr.clone())
}

pub fn child_pid(child: &JsChild) -> Option<f64> {
    child.with(|child| child.pid.map(f64::from))
}

pub fn child_exit_code(child: &JsChild) -> Option<f64> {
    child.with(|child| child.exit_code)
}

pub fn child_signal_code(child: &JsChild) -> Option<JsString> {
    child.with(|child| child.signal_code.clone())
}

pub fn child_killed(child: &JsChild) -> bool {
    child.with(|child| child.killed)
}

pub fn child_unref(child: &JsChild) {
    child.with_mut(|child| child.referenced = false);
}

#[cfg(unix)]
fn process_signal_send(pid: i32, signal: &str) -> Result<(), &'static str> {
    use std::process::{Command, Stdio};

    let launcher = ["/usr/bin/kill", "/bin/kill"]
        .into_iter()
        .find(|candidate| std::path::Path::new(candidate).is_file())
        .unwrap_or("kill");
    let mut command = Command::new(launcher);
    process_env_apply(&mut command);
    command
        .env("LC_ALL", "C")
        .arg("-s")
        .arg(signal.strip_prefix("SIG").unwrap_or(signal))
        .arg("--")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = command.output().map_err(|_| "EIO")?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    if stderr.contains("no such process") {
        Err("ESRCH")
    } else if stderr.contains("operation not permitted") || stderr.contains("permission denied") {
        Err("EPERM")
    } else if stderr.contains("invalid argument") || stderr.contains("invalid signal") {
        Err("EINVAL")
    } else {
        Err("EIO")
    }
}

#[cfg(not(unix))]
fn process_signal_send(_pid: i32, _signal: &str) -> Result<(), &'static str> {
    Err("ENOSYS")
}

fn child_signal_number(name: &str) -> Option<i32> {
    Some(match name {
        "SIGHUP" => 1,
        "SIGINT" => 2,
        "SIGQUIT" => 3,
        "SIGILL" => 4,
        "SIGTRAP" => 5,
        "SIGABRT" => 6,
        "SIGBUS" => 7,
        "SIGFPE" => 8,
        "SIGKILL" => 9,
        "SIGUSR1" => 10,
        "SIGSEGV" => 11,
        "SIGUSR2" => 12,
        "SIGPIPE" => 13,
        "SIGALRM" => 14,
        "SIGTERM" => 15,
        "SIGCHLD" => 17,
        "SIGCONT" => 18,
        "SIGSTOP" => 19,
        "SIGTSTP" => 20,
        "SIGTTIN" => 21,
        "SIGTTOU" => 22,
        "SIGURG" => 23,
        "SIGXCPU" => 24,
        "SIGXFSZ" => 25,
        "SIGVTALRM" => 26,
        "SIGPROF" => 27,
        "SIGWINCH" => 28,
        "SIGIO" => 29,
        "SIGPWR" => 30,
        "SIGSYS" => 31,
        _ => return None,
    })
}

fn child_send_signal(child: &JsChild, signal: &str) -> bool {
    #[cfg(windows)]
    {
        let number = signal
            .parse::<i32>()
            .ok()
            .or_else(|| child_signal_number(signal));
        let Some(number @ (0 | 2 | 3 | 9 | 15)) = number else {
            return false;
        };
        child.with_mut(|child| {
            let Some(process) = child.process.as_mut() else {
                return false;
            };
            if !matches!(process.try_wait(), Ok(None)) {
                return false;
            }
            if number != 0 && process.kill().is_err() {
                return false;
            }
            child.killed = true;
            if number != 0 {
                child.windows_exit_signal = Some(string(match number {
                    2 => "SIGINT",
                    3 => "SIGQUIT",
                    9 => "SIGKILL",
                    _ => "SIGTERM",
                }));
            }
            true
        })
    }
    #[cfg(not(windows))]
    {
        let Some(pid) = child.with(|child| child.process.as_ref().map(std::process::Child::id))
        else {
            return false;
        };
        let sent = process_signal_send(pid as i32, signal).is_ok();
        if sent {
            child.with_mut(|child| child.killed = true);
        }
        sent
    }
}

pub fn child_kill(child: &JsChild, signal: &JsString) -> bool {
    if child_signal_number(signal).is_none() {
        throw_type_error(format!("Unknown signal: {signal}"));
    }
    child_send_signal(child, signal)
}

pub fn child_kill_num(child: &JsChild, signal: f64) -> bool {
    child_send_signal(child, &(signal as i32).to_string())
}

fn process_kill_pid(pid: f64) -> i32 {
    if pid.is_finite() && pid.fract() == 0.0 && pid >= i32::MIN as f64 && pid <= i32::MAX as f64 {
        return pid as i32;
    }
    throw_type_error_code(
        format!(
            "The \"pid\" argument must be of type number. Received type number ({})",
            format_number(pid)
        ),
        "ERR_INVALID_ARG_TYPE",
    )
}

#[cfg(unix)]
fn process_probe(pid: i32) -> Result<(), &'static str> {
    use rustix::process::{
        Pid, test_kill_current_process_group, test_kill_process, test_kill_process_group,
    };
    let result = if pid == 0 {
        test_kill_current_process_group()
    } else if pid > 0 {
        test_kill_process(Pid::from_raw(pid).expect("positive pid"))
    } else if let Some(group) = pid.checked_neg().and_then(Pid::from_raw) {
        test_kill_process_group(group)
    } else {
        return Err("ESRCH");
    };
    result.map_err(|error| match error {
        rustix::io::Errno::SRCH => "ESRCH",
        rustix::io::Errno::PERM => "EPERM",
        _ => "EIO",
    })
}

#[cfg(windows)]
fn process_probe(pid: i32) -> Result<(), &'static str> {
    use winsafe::{HPROCESS, co, prelude::*};
    if pid == 0 {
        return Ok(());
    }
    let access = co::PROCESS::TERMINATE | co::PROCESS::QUERY_INFORMATION | co::PROCESS::SYNCHRONIZE;
    let handle = HPROCESS::OpenProcess(access, false, pid as u32).map_err(|error| {
        if error == co::ERROR::INVALID_PARAMETER {
            "ESRCH"
        } else if error == co::ERROR::ACCESS_DENIED {
            "EPERM"
        } else {
            "EIO"
        }
    })?;
    if handle.GetExitCodeProcess().map_err(|_| "EIO")? != 259 {
        return Err("ESRCH");
    }
    match handle.WaitForSingleObject(Some(0)).map_err(|_| "EIO")? {
        co::WAIT::TIMEOUT => Ok(()),
        co::WAIT::OBJECT_0 => Err("ESRCH"),
        _ => Err("EIO"),
    }
}

#[cfg(not(any(unix, windows)))]
fn process_probe(_pid: i32) -> Result<(), &'static str> {
    Err("ENOSYS")
}

fn process_kill_send(pid: i32, signal: &str) -> bool {
    match process_signal_send(pid, signal) {
        Ok(()) => true,
        Err(code) => throw_error_code(format!("kill {code}"), code),
    }
}

pub fn process_kill_named(pid: f64, signal: &JsString) -> bool {
    let pid = process_kill_pid(pid);
    if child_signal_number(signal).is_none() {
        throw_type_error(format!("Unknown signal: {signal}"));
    }
    process_kill_send(pid, signal)
}

pub fn process_kill_num(pid: f64, signal: f64) -> bool {
    let pid = process_kill_pid(pid);
    if signal == 0.0 {
        return match process_probe(pid) {
            Ok(()) => true,
            Err(code) => throw_error_code(format!("kill {code}"), code),
        };
    }
    process_kill_send(pid, &(signal as i32).to_string())
}

pub fn child_on_spawn(child: &JsChild, callback: Rc<dyn Fn()>, trace: ChildTrace) {
    child.with_mut(|child| {
        if let Some(listeners) = &mut child.spawn_listeners {
            listeners.push(ChildSpawnListener {
                invoke: callback,
                trace,
            });
        }
    });
}

pub fn child_on_exit(
    child: &JsChild,
    callback: Rc<dyn Fn(Option<f64>, Option<JsString>)>,
    trace: ChildTrace,
) {
    child.with_mut(|child| {
        if !child.settled {
            child.exit_listeners.push(ChildExitListener {
                invoke: callback,
                trace,
            });
        }
    });
}

pub fn child_on_close(
    child: &JsChild,
    callback: Rc<dyn Fn(Option<f64>, Option<JsString>)>,
    trace: ChildTrace,
) {
    child.with_mut(|child| {
        if !child.settled {
            child.close_listeners.push(ChildExitListener {
                invoke: callback,
                trace,
            });
        }
    });
}

pub fn child_on_error(child: &JsChild, callback: Rc<dyn Fn(JsError)>, trace: ChildTrace) {
    child.with_mut(|child| {
        if !child.settled {
            child.error_listeners.push(ChildErrorListener {
                invoke: callback,
                trace,
            });
        }
    });
}

enum ChildOutcome {
    Exit(Option<f64>, Option<JsString>),
    Error(JsError),
}

fn child_poll(child: &JsChild) -> Option<ChildOutcome> {
    child.with_mut(|child| {
        if let Some((code, signal)) = child.pending_exit.clone() {
            if child.ipc.as_ref().is_some_and(child_ipc_open) {
                return None;
            }
            child.pending_exit = None;
            return Some(ChildOutcome::Exit(code, signal));
        }
        if let Some(error) = child.spawn_error.take() {
            child.exit_code = child.spawn_errno.map(|errno| -f64::from(errno));
            return Some(ChildOutcome::Error(error));
        }
        let status = match child.process.as_mut()?.try_wait() {
            Ok(Some(status)) => status,
            Ok(None) => return None,
            Err(_) => {
                child.process = None;
                return Some(ChildOutcome::Exit(None, None));
            }
        };
        child.process = None;
        if child.bun_exited.is_some() {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                child.bun_exit_code = status
                    .code()
                    .map(f64::from)
                    .or_else(|| status.signal().map(|signal| f64::from(128 + signal)));
            }
            #[cfg(not(unix))]
            {
                child.bun_exit_code = status.code().map(f64::from);
            }
        }
        let signal = child_exit_signal(&status);
        #[cfg(windows)]
        let signal = child.windows_exit_signal.take().or(signal);
        child.signal_code = signal.clone();
        if child.bun_exited.is_some() && signal.is_some() {
            child.killed = true;
        }
        child.exit_code = if signal.is_some() {
            None
        } else {
            status.code().map(f64::from)
        };
        let outcome = (child.exit_code, signal);
        if child.ipc.as_ref().is_some_and(child_ipc_open) {
            child.pending_exit = Some(outcome);
            None
        } else {
            Some(ChildOutcome::Exit(outcome.0, outcome.1))
        }
    })
}

fn children_dispatch_one() -> bool {
    let ready = ASYNC_CHILDREN.with(|children| {
        children
            .borrow()
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, child)| child_poll(child).map(|outcome| (index, outcome)))
    });
    let Some((index, outcome)) = ready else {
        return false;
    };
    let child = ASYNC_CHILDREN.with(|children| children.borrow()[index].clone());
    let (stdin, stdout, stderr) = child.with(|child| {
        (
            child.stdin.clone(),
            child.stdout.clone(),
            child.stderr.clone(),
        )
    });
    if matches!(outcome, ChildOutcome::Exit(..)) {
        if let Some(stream) = &stdout {
            child_stream_drain_after_exit(stream);
        }
        if let Some(stream) = &stderr {
            child_stream_drain_after_exit(stream);
        }
    }
    if let Some(writer) = &stdin {
        child_writer_destroy(writer);
    }
    let child = ASYNC_CHILDREN.with(|children| children.borrow_mut().remove(index));
    let (exit_listeners, close_listeners, error_listeners) = child.with_mut(|child| {
        child.settled = true;
        child.referenced = false;
        (
            std::mem::take(&mut child.exit_listeners),
            std::mem::take(&mut child.close_listeners),
            std::mem::take(&mut child.error_listeners),
        )
    });
    match outcome {
        ChildOutcome::Exit(code, signal) => {
            if let Some(promise) = child.with(|child| child.bun_exited.clone()) {
                if let Some(code) = child.with(|child| child.bun_exit_code) {
                    let _ = promise_fulfill(&promise, code);
                } else {
                    let _ = promise_reject(
                        &promise,
                        caught_value(error_new("Error", string("Failed to wait for subprocess"))),
                    );
                }
            }
            drop(error_listeners);
            for listener in exit_listeners {
                (listener.invoke)(code, signal.clone());
            }
            for listener in close_listeners {
                (listener.invoke)(code, signal.clone());
            }
        }
        ChildOutcome::Error(error) => {
            drop(exit_listeners);
            if error_listeners.is_empty() {
                throw_value(error);
            }
            for listener in error_listeners {
                (listener.invoke)(error.clone());
            }
            if let Some(stream) = stdout {
                child_stream_fail(&stream);
            }
            if let Some(stream) = stderr {
                child_stream_fail(&stream);
            }
            let code = child.with(|child| child.exit_code);
            for listener in close_listeners {
                (listener.invoke)(code, None);
            }
        }
    }
    true
}

fn children_referenced_pending() -> bool {
    ASYNC_CHILDREN.with(|children| {
        children
            .borrow()
            .iter()
            .any(|child| child.with(|child| child.referenced))
    })
}

fn children_failed_pending() -> bool {
    ASYNC_CHILDREN.with(|children| {
        children
            .borrow()
            .iter()
            .any(|child| child.with(|child| child.spawn_error.is_some()))
    })
}

fn children_wait(timeout: Option<std::time::Duration>) {
    let polling_interval = std::time::Duration::from_millis(1);
    let wait = timeout.map_or(polling_interval, |timeout| timeout.min(polling_interval));
    if !wait.is_zero() {
        std::thread::sleep(wait);
    }
}

fn children_finish() {
    let children = ASYNC_CHILDREN.with(|children| std::mem::take(&mut *children.borrow_mut()));
    for child in children {
        child.with_mut(ClearEdges::clear_edges);
    }
}

#[cfg(test)]
mod child_spawn_event_tests {
    use super::*;

    #[test]
    fn child_spawn_tick_precedes_data_and_exit_and_closes_registration() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let node = std::env::var("JS_RUST_TEST_NODE").unwrap_or_else(|_| "node".into());
        let child = child_spawn_options(
            &string(&node),
            &array_new(vec![
                string("-e"),
                string("process.stdout.write('x'); process.exitCode = 7"),
            ]),
            0.0,
            3.0,
            0.0,
            0.0,
            0.0,
            false,
            false,
            &array_new(Vec::new()),
            &string(""),
        );
        assert!(child_pid(&child).is_some());
        // A user tick queued before attaching listeners still runs after spawn.
        let tick = events.clone();
        let later = child.clone();
        process_next_tick(Box::new(move || {
            tick.borrow_mut().push("tick");
            child_on_spawn(&later, Rc::new(|| panic!("late listener")), Rc::new(|_| {}));
        }));
        let first = events.clone();
        let inside = child.downgrade();
        let traces = Rc::new(Cell::new(0));
        let traced = traces.clone();
        child_on_spawn(
            &child,
            Rc::new(move || {
                first.borrow_mut().push("first");
                child_on_spawn(
                    &inside.upgrade().unwrap(),
                    Rc::new(|| panic!("reentrant listener")),
                    Rc::new(|_| {}),
                );
            }),
            Rc::new(move |_| traced.set(traced.get() + 1)),
        );
        let second = events.clone();
        child_on_spawn(
            &child,
            Rc::new(move || second.borrow_mut().push("second")),
            Rc::new(|_| {}),
        );
        let data = events.clone();
        child_stream_on_data(
            &child_stdout(&child).unwrap(),
            Rc::new(move |_| data.borrow_mut().push("data")),
            Rc::new(|_| {}),
            false,
        );
        let exit = events.clone();
        child_on_exit(
            &child,
            Rc::new(move |_, _| exit.borrow_mut().push("exit")),
            Rc::new(|_| {}),
        );
        assert!(events.borrow().is_empty());
        child.with(|child| child.trace(&mut Tracer { visit: &mut |_| {} }));
        assert_eq!(traces.get(), 1);
        run_event_loop();
        let log = events.borrow();
        assert_eq!(&log[..3], &["first", "second", "tick"]);
        assert_eq!(log.len(), 5);
        assert!(log[3..].contains(&"data") && log[3..].contains(&"exit"));
        assert_eq!(child_exit_code(&child), Some(7.0));
        assert!(child.with(|child| child.spawn_listeners.is_none()));
        assert_eq!(Rc::strong_count(&traces), 1);
        drop(child);
        finish();
        assert_eq!(live_heap_objects(), 0);
    }

    #[test]
    fn child_spawn_failure_never_queues_or_retains_a_spawn_listener() {
        let child = child_register(
            &string("missing"),
            Err(std::io::ErrorKind::NotFound.into()),
            false,
            false,
            false,
        );
        let errors = Rc::new(Cell::new(0));
        let observed = errors.clone();
        child_on_error(
            &child,
            Rc::new(move |_| observed.set(observed.get() + 1)),
            Rc::new(|_| {}),
        );
        child_on_spawn(&child, Rc::new(|| panic!("failed spawn")), Rc::new(|_| {}));
        assert!(child.with(|child| child.spawn_listeners.is_none()));
        run_event_loop();
        assert_eq!(errors.get(), 1);
        drop(child);
        finish();
        assert_eq!(live_heap_objects(), 0);
    }
}
