struct ProcessSignalListener {
    id: u64,
    identity: usize,
    once: bool,
    callback: Rc<dyn Fn()>,
}

struct ProcessSignalRegistration {
    signal: i32,
    flag: Arc<std::sync::atomic::AtomicBool>,
    hook: signal_hook::SigId,
    listeners: Vec<ProcessSignalListener>,
}

type ProcessSignalSnapshot = Vec<(u64, bool, Rc<dyn Fn()>)>;

thread_local! {
    static PROCESS_SIGNAL_REGISTRATIONS: RefCell<Vec<ProcessSignalRegistration>> = const { RefCell::new(Vec::new()) };
    static NEXT_PROCESS_SIGNAL_LISTENER_ID: Cell<u64> = const { Cell::new(1) };
}

/// The number of a signal, or 0 for a name this platform does not deliver:
/// Node then keeps the listener as one for an ordinary event of that name.
pub fn process_signal_number(signal: &JsString) -> f64 {
    let name = signal.well_formed_utf8().unwrap_or("");
    if !os_signal_supported(signal) {
        return 0.0;
    }
    let number = match name {
        "SIGINT" => 2,
        "SIGTERM" => 15,
        "SIGWINCH" => 28,
        #[cfg(unix)]
        name => {
            use signal_hook::consts::signal;
            match name {
                "SIGHUP" => signal::SIGHUP,
                "SIGQUIT" => signal::SIGQUIT,
                "SIGTRAP" => signal::SIGTRAP,
                "SIGABRT" => signal::SIGABRT,
                "SIGBUS" => signal::SIGBUS,
                "SIGUSR1" => signal::SIGUSR1,
                "SIGUSR2" => signal::SIGUSR2,
                "SIGPIPE" => signal::SIGPIPE,
                "SIGALRM" => signal::SIGALRM,
                "SIGCHLD" => signal::SIGCHLD,
                "SIGCONT" => signal::SIGCONT,
                "SIGTSTP" => signal::SIGTSTP,
                "SIGTTIN" => signal::SIGTTIN,
                "SIGTTOU" => signal::SIGTTOU,
                "SIGURG" => signal::SIGURG,
                "SIGXCPU" => signal::SIGXCPU,
                "SIGXFSZ" => signal::SIGXFSZ,
                "SIGVTALRM" => signal::SIGVTALRM,
                "SIGPROF" => signal::SIGPROF,
                "SIGIO" => signal::SIGIO,
                "SIGSYS" => signal::SIGSYS,
                "SIGKILL" | "SIGSTOP" => throw_error("uv_signal_start EINVAL".into()),
                name => throw_error_code(format!("js-rust: listeners for {name} are not ported"), "JSR1031"),
            }
        }
        #[cfg(not(unix))]
        name => throw_error_code(format!("js-rust: listeners for {name} are not ported"), "JSR1031"),
    };
    f64::from(number)
}

pub fn os_signal_supported(signal: &JsString) -> bool {
    let name = signal.well_formed_utf8().unwrap_or("");
    #[cfg(windows)]
    let names = ["SIGABRT", "SIGBREAK", "SIGFPE", "SIGHUP", "SIGILL", "SIGINT", "SIGKILL", "SIGQUIT", "SIGSEGV", "SIGTERM", "SIGWINCH"].as_slice();
    #[cfg(target_os = "macos")]
    let names = ["SIGHUP", "SIGINT", "SIGQUIT", "SIGILL", "SIGTRAP", "SIGABRT", "SIGFPE", "SIGKILL", "SIGBUS", "SIGSEGV", "SIGSYS", "SIGPIPE", "SIGALRM", "SIGTERM", "SIGURG", "SIGSTOP", "SIGTSTP", "SIGCONT", "SIGCHLD", "SIGTTIN", "SIGTTOU", "SIGIO", "SIGXCPU", "SIGXFSZ", "SIGVTALRM", "SIGPROF", "SIGWINCH", "SIGUSR1", "SIGUSR2"].as_slice();
    #[cfg(all(unix, not(target_os = "macos")))]
    let names = ["SIGHUP", "SIGINT", "SIGQUIT", "SIGILL", "SIGTRAP", "SIGABRT", "SIGBUS", "SIGFPE", "SIGKILL", "SIGUSR1", "SIGSEGV", "SIGUSR2", "SIGPIPE", "SIGALRM", "SIGTERM", "SIGCHLD", "SIGCONT", "SIGSTOP", "SIGTSTP", "SIGTTIN", "SIGTTOU", "SIGURG", "SIGXCPU", "SIGXFSZ", "SIGVTALRM", "SIGPROF", "SIGWINCH", "SIGIO", "SIGSYS"].as_slice();
    names.contains(&name)
}

pub fn process_signal_on(signal: f64, identity: usize, callback: Rc<dyn Fn()>, once: bool) {
    let signal = signal as i32;
    if signal == 0 {
        return;
    }
    PROCESS_SIGNAL_REGISTRATIONS.with(|registrations| {
        let mut registrations = registrations.borrow_mut();
        let index = registrations.iter().position(|entry| entry.signal == signal);
        let index = match index {
            Some(index) => index,
            None => {
                let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let hook = signal_hook::flag::register(signal, Arc::clone(&flag))
                    .unwrap_or_else(|error| throw_error(format!("failed to register signal: {error}")));
                registrations.push(ProcessSignalRegistration {
                    signal,
                    flag,
                    hook,
                    listeners: Vec::new(),
                });
                registrations.len() - 1
            }
        };
        let id = NEXT_PROCESS_SIGNAL_LISTENER_ID.with(|next| {
            let id = next.get();
            next.set(id.checked_add(1).expect("js-rust: exhausted signal listener ids"));
            id
        });
        registrations[index].listeners.push(ProcessSignalListener {
            id,
            identity,
            once,
            callback,
        });
    });
}

pub fn process_signal_off(signal: f64, identity: usize) {
    let signal = signal as i32;
    PROCESS_SIGNAL_REGISTRATIONS.with(|registrations| {
        let mut registrations = registrations.borrow_mut();
        let Some(registration_index) = registrations.iter().position(|entry| entry.signal == signal)
        else {
            return;
        };
        let Some(listener_index) = registrations[registration_index]
            .listeners
            .iter()
            .position(|listener| listener.identity == identity)
        else {
            return;
        };
        registrations[registration_index].listeners.remove(listener_index);
        if registrations[registration_index].listeners.is_empty() {
            let registration = registrations.remove(registration_index);
            signal_hook::low_level::unregister(registration.hook);
        }
    });
}

fn process_signals_dispatch_one() -> bool {
    use std::sync::atomic::Ordering;

    let delivery = PROCESS_SIGNAL_REGISTRATIONS.with(|registrations| {
        let mut registrations = registrations.borrow_mut();
        let index = registrations
            .iter()
            .position(|entry| entry.flag.swap(false, Ordering::SeqCst))?;
        let snapshot: ProcessSignalSnapshot = registrations[index]
            .listeners
            .iter()
            .map(|listener| (listener.id, listener.once, Rc::clone(&listener.callback)))
            .collect();
        let once_ids: HashSet<u64> = snapshot
            .iter()
            .filter_map(|(id, once, _)| once.then_some(*id))
            .collect();
        registrations[index]
            .listeners
            .retain(|listener| !once_ids.contains(&listener.id));
        if registrations[index].listeners.is_empty() {
            let registration = registrations.remove(index);
            signal_hook::low_level::unregister(registration.hook);
        }
        Some(snapshot)
    });
    let Some(delivery) = delivery else {
        return false;
    };
    for (_, _, callback) in delivery {
        callback();
    }
    true
}

fn process_signals_finish() {
    PROCESS_SIGNAL_REGISTRATIONS.with(|registrations| {
        for registration in registrations.borrow_mut().drain(..) {
            signal_hook::low_level::unregister(registration.hook);
        }
    });
}

// signal-hook may receive a signal on the stdin/helper thread. Its atomic
// flag does not interrupt the event-loop thread's blocking I/O wait.
fn process_signal_deadline() -> Option<std::time::Instant> {
    PROCESS_SIGNAL_REGISTRATIONS.with(|registrations| {
        (!registrations.borrow().is_empty()).then(|| {
            std::time::Instant::now() + std::time::Duration::from_millis(50)
        })
    })
}
