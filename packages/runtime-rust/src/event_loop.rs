include!("network_loop.rs");

/// Final safe point for generated executables.
///
/// The optional audit is test-only instrumentation: production binaries pay
/// only the final cycle pass, while differential tests can prove that every
/// traced array/record object was released.
pub fn finish() {
    ffi_foreign_finish();
    effect_context_finish();
    terminal_finish();
    process_signals_finish();
    readline_finish();
    stdin_finish();
    fs_renames_finish();
    bun_files_finish();
    fs_watchers_finish();
    children_finish();
    child_writers_finish();
    child_ipc_finish();
    child_streams_finish();
    loop_net_finish();
    dgram_finish();
    tls_ca_finish();
    diagnostics_finish();
    async_local_finish();
    errors_finish();
    #[cfg(any(feature = "island-eval", feature = "island-v8"))]
    island_eval_finish();
    live_dyn_refs_clear();
    PROCESS_ARGV.with(|slot| *slot.borrow_mut() = None);
    template_strings_clear();
    TIMER_TASKS.with(|tasks| tasks.borrow_mut().clear());
    IMMEDIATE_TASKS.with(|tasks| tasks.borrow_mut().clear());
    MICROTASKS.with(|tasks| tasks.borrow_mut().clear());
    native_modules_finish();
    NEXT_TICKS.with(|tasks| tasks.borrow_mut().clear());
    ASYNC_WORK.with(|tasks| tasks.borrow_mut().clear());
    PROMISE_CHECKS.with(|checks| checks.borrow_mut().clear());
    UNHANDLED_REJECTION_HANDLER.with(|handler| *handler.borrow_mut() = None);
    REJECTION_HANDLED_HANDLER.with(|handler| *handler.borrow_mut() = None);
    ENTRY_PROMISE_OUTCOME.with(|outcome| *outcome.borrow_mut() = None);
    promises_finish();
    collect_cycles();
    audit_finished_heap();
}

/// Minimal process teardown for generated programs proven not to schedule
/// promises, callbacks, I/O, timers, signals, or foreign work.
pub fn finish_sync() {
    live_dyn_refs_clear();
    PROCESS_ARGV.with(|slot| *slot.borrow_mut() = None);
    template_strings_clear();
    native_modules_finish();
    errors_finish();
    promises_finish();
    collect_cycles();
    audit_finished_heap();
}

fn audit_finished_heap() {
    if std::env::var_os("JS_RUST_RUST_HEAP_AUDIT").is_some() {
        let live = live_heap_objects();
        assert_eq!(live, 0, "js-rust: {live} Rust heap object(s) still live");
    }
}

pub fn had_unhandled_rejection() -> bool {
    UNHANDLED_REJECTION.with(Cell::get)
}

struct TimerTask {
    id: u64,
    turn: u64,
    due: std::time::Instant,
    delay: std::time::Duration,
    repeat: bool,
    referenced: bool,
    callback: Box<dyn FnMut()>,
}

struct ImmediateTask {
    id: u64,
    turn: u64,
    referenced: bool,
    callback: Box<dyn FnOnce()>,
}

fn timer_delay(delay_ms: f64) -> std::time::Duration {
    let delay_ms = if delay_ms.is_finite() && delay_ms >= 1.0 && delay_ms <= f64::from(i32::MAX) {
        delay_ms.trunc() as u64
    } else {
        1
    };
    std::time::Duration::from_millis(delay_ms)
}

fn event_loop_wait_timeout(
    next_due: Option<std::time::Instant>,
    cooperative: bool,
) -> Option<std::time::Duration> {
    let wait = next_due.and_then(|due| due.checked_duration_since(std::time::Instant::now()));
    if !cooperative {
        return wait;
    }
    let quantum = std::time::Duration::from_millis(1);
    Some(wait.map_or(quantum, |timeout| timeout.min(quantum)))
}

fn timer_schedule(callback: Box<dyn FnMut()>, delay_ms: f64, repeat: bool) -> f64 {
    let registered_context = async_context_capture();
    let mut callback = callback;
    let callback: Box<dyn FnMut()> = Box::new(move || {
        let _context_guard = async_context_install(registered_context.clone());
        callback();
    });
    let delay = timer_delay(delay_ms);
    let id = NEXT_TIMER_ID.with(|next| {
        let id = next.get();
        next.set(id.checked_add(1).expect("js-rust: exhausted timer ids"));
        id
    });
    TIMER_TASKS.with(|tasks| {
        let turn = EVENT_TURN.with(|turn| turn.get());
        let phase = EVENT_PHASE.with(|phase| phase.get());
        tasks.borrow_mut().push(TimerTask {
            id,
            turn: if phase == 1 || phase == 2 {
                turn + 1
            } else {
                turn
            },
            due: std::time::Instant::now() + delay,
            delay,
            repeat,
            referenced: true,
            callback,
        });
    });
    id as f64
}

pub fn timer_set_timeout(callback: Box<dyn FnMut()>, delay_ms: f64) {
    let _ = timer_schedule(callback, delay_ms, false);
}

pub fn timer_set_timeout_handle(callback: Box<dyn FnMut()>, delay_ms: f64) -> f64 {
    timer_schedule(callback, delay_ms, false)
}

pub fn timer_set_interval(callback: Box<dyn FnMut()>, delay_ms: f64) -> f64 {
    timer_schedule(callback, delay_ms, true)
}

pub fn timer_clear(id: f64) {
    if !id.is_finite() || id.fract() != 0.0 || id < 1.0 || id > u64::MAX as f64 {
        return;
    }
    let id = id as u64;
    TIMER_TASKS.with(|tasks| tasks.borrow_mut().retain(|task| task.id != id));
    FIRING_TIMER_ID.with(|firing| {
        if firing.get() == id {
            FIRING_TIMER_CLEARED.with(|cleared| cleared.set(true));
        }
    });
}

pub fn timer_set_ref(id: f64, referenced: bool) -> f64 {
    if id.is_finite() && id.fract() == 0.0 && id >= 1.0 && id <= u64::MAX as f64 {
        let id = id as u64;
        TIMER_TASKS.with(|tasks| {
            if let Some(task) = tasks.borrow_mut().iter_mut().find(|task| task.id == id) {
                task.referenced = referenced;
            }
        });
        FIRING_TIMER_ID.with(|firing| {
            if firing.get() == id {
                FIRING_TIMER_REFERENCED.with(|value| value.set(referenced));
            }
        });
    }
    id
}

pub fn timer_has_ref(id: f64) -> bool {
    if !id.is_finite() || id.fract() != 0.0 || id < 1.0 || id > u64::MAX as f64 {
        return false;
    }
    let id = id as u64;
    let pending = TIMER_TASKS.with(|tasks| {
        tasks
            .borrow()
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.referenced)
    });
    pending.unwrap_or_else(|| {
        FIRING_TIMER_ID.with(|firing| firing.get() == id)
            && FIRING_TIMER_REFERENCED.with(|referenced| referenced.get())
    })
}

pub fn timer_refresh(id: f64) -> f64 {
    if !id.is_finite() || id.fract() != 0.0 || id < 1.0 || id > u64::MAX as f64 {
        return id;
    }
    let id_int = id as u64;
    let refreshed = TIMER_TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        if let Some(task) = tasks.iter_mut().find(|task| task.id == id_int) {
            task.due = std::time::Instant::now() + task.delay;
            true
        } else {
            false
        }
    });
    if !refreshed {
        FIRING_TIMER_ID.with(|firing| {
            if firing.get() == id_int {
                FIRING_TIMER_REFRESHED.with(|refreshed| refreshed.set(true));
            }
        });
    }
    id
}

/// Fire the earliest armed timer, sleeping to its deadline, and report
/// whether one was armed at all.
///
/// Module evaluation runs BEFORE `run_event_loop` starts, so an island
/// `await` on a promise that only a timer can settle would otherwise be
/// unsettleable and reach ERR_MODULE_PROMISE_PENDING. This drives the
/// timer phase alone — the only phase able to settle such a promise —
/// which keeps the pump small and its ordering identical to the loop's
/// (same earliest-`(due, id)` choice, same re-arm on repeat/refresh).
///
/// Turn gating is deliberately NOT applied: there is no loop turn to
/// belong to yet, and a timer armed during module evaluation must still
/// be reachable from the same evaluation.
pub fn timers_pump_once() -> bool {
    if async_work_dispatch_one(u64::MAX) {
        return true;
    }
    let Some(due) = TIMER_TASKS.with(|tasks| tasks.borrow().iter().map(|task| task.due).min())
    else {
        return false;
    };
    if let Some(wait) = due.checked_duration_since(std::time::Instant::now()) {
        std::thread::sleep(wait);
    }
    let now = std::time::Instant::now();
    let timer = TIMER_TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        let index = tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| task.due <= now)
            .min_by_key(|(_, task)| (task.due, task.id))
            .map(|(index, _)| index)?;
        Some(tasks.swap_remove(index))
    });
    let Some(mut timer) = timer else {
        return true;
    };
    FIRING_TIMER_ID.with(|id| id.set(timer.id));
    FIRING_TIMER_REFRESHED.with(|refreshed| refreshed.set(false));
    FIRING_TIMER_CLEARED.with(|cleared| cleared.set(false));
    FIRING_TIMER_REFERENCED.with(|referenced| referenced.set(timer.referenced));
    (timer.callback)();
    let refreshed = FIRING_TIMER_REFRESHED.with(|refreshed| refreshed.get());
    let cleared = FIRING_TIMER_CLEARED.with(|cleared| cleared.get());
    timer.referenced = FIRING_TIMER_REFERENCED.with(|referenced| referenced.get());
    FIRING_TIMER_ID.with(|id| id.set(0));
    if !cleared && (timer.repeat || refreshed) {
        timer.due = std::time::Instant::now() + timer.delay;
        TIMER_TASKS.with(|tasks| tasks.borrow_mut().push(timer));
    }
    true
}

pub fn timer_set_immediate(callback: Box<dyn FnOnce()>) -> f64 {
    let registered_context = async_context_capture();
    let callback: Box<dyn FnOnce()> = Box::new(move || {
        let _context_guard = async_context_install(registered_context);
        callback();
    });
    let id = NEXT_IMMEDIATE_ID.with(|next| {
        let id = next.get();
        next.set(id.checked_add(1).expect("js-rust: exhausted immediate ids"));
        id
    });
    let turn = EVENT_TURN.with(|turn| turn.get());
    let phase = EVENT_PHASE.with(|phase| phase.get());
    IMMEDIATE_TASKS.with(|tasks| {
        tasks.borrow_mut().push(ImmediateTask {
            id,
            turn: if phase == 2 { turn + 1 } else { turn },
            referenced: true,
            callback,
        });
    });
    id as f64
}

pub fn timer_clear_immediate(id: f64) {
    if !id.is_finite() || id.fract() != 0.0 || id < 1.0 || id > u64::MAX as f64 {
        return;
    }
    IMMEDIATE_TASKS.with(|tasks| tasks.borrow_mut().retain(|task| task.id != id as u64));
}

pub fn timer_set_immediate_ref(id: f64, referenced: bool) -> f64 {
    if id.is_finite() && id.fract() == 0.0 && id >= 1.0 && id <= u64::MAX as f64 {
        let id = id as u64;
        IMMEDIATE_TASKS.with(|tasks| {
            if let Some(task) = tasks.borrow_mut().iter_mut().find(|task| task.id == id) {
                task.referenced = referenced;
            }
        });
    }
    id
}

pub fn timer_immediate_has_ref(id: f64) -> bool {
    if !id.is_finite() || id.fract() != 0.0 || id < 1.0 || id > u64::MAX as f64 {
        return false;
    }
    let id = id as u64;
    IMMEDIATE_TASKS.with(|tasks| {
        tasks
            .borrow()
            .iter()
            .find(|task| task.id == id)
            .is_some_and(|task| task.referenced)
    })
}

/// Work that Node hands to its thread pool: file system calls, compression,
/// lookups. The operation runs at once; its outcome is delivered by the poll
/// phase of a later turn, so ticks, microtasks and the immediates of this turn
/// come first. An exception of `complete` is an uncaught one.
pub fn async_work<T: 'static>(
    operation: impl FnOnce() -> T,
    complete: impl FnOnce(Result<T, Caught>) + 'static,
) {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation))
        .map_err(caught_from_panic);
    let registered_context = async_context_capture();
    let turn = EVENT_TURN.with(Cell::get);
    ASYNC_WORK.with(|tasks| {
        tasks.borrow_mut().push_back((
            turn,
            Box::new(move || {
                let _context_guard = async_context_install(registered_context);
                complete(outcome);
            }),
        ));
    });
}

fn async_work_pending() -> bool {
    ASYNC_WORK.with(|tasks| !tasks.borrow().is_empty())
}

/// Completes the oldest work that was requested before `turn`.
fn async_work_dispatch_one(turn: u64) -> bool {
    let task = ASYNC_WORK.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        tasks.front().is_some_and(|(requested, _)| *requested < turn).then(|| tasks.pop_front())
    });
    let Some(Some((_, task))) = task else {
        return false;
    };
    EVENT_PHASE.with(|phase| phase.set(0));
    task();
    true
}

pub fn timer_queue_microtask(callback: Box<dyn FnOnce()>) {
    let registered_context = async_context_capture();
    MICROTASKS.with(|tasks| {
        tasks.borrow_mut().push_back(Box::new(move || {
            let _context_guard = async_context_install(registered_context);
            callback();
        }));
    });
}

pub fn process_next_tick(callback: Box<dyn FnOnce()>) {
    let registered_context = async_context_capture();
    NEXT_TICKS.with(|tasks| {
        tasks.borrow_mut().push_back(Box::new(move || {
            let _context_guard = async_context_install(registered_context);
            callback();
        }));
    });
}

pub fn process_active_resources() -> JsArray<JsString> {
    let timer_count = TIMER_TASKS.with(|tasks| tasks.borrow().len())
        + usize::from(
            FIRING_TIMER_ID.with(|id| id.get() != 0)
                && FIRING_TIMER_CLEARED.with(|cleared| !cleared.get()),
        );
    let immediate_count = IMMEDIATE_TASKS.with(|tasks| tasks.borrow().len());
    let rename_count = FS_RENAME_CALLBACKS.with(|callbacks| callbacks.borrow().len())
        + ASYNC_WORK.with(|tasks| tasks.borrow().len());
    let mut resources = Vec::with_capacity(timer_count + immediate_count + rename_count);
    resources.extend((0..timer_count).map(|_| string("Timeout")));
    resources.extend((0..immediate_count).map(|_| string("Immediate")));
    resources.extend((0..rename_count).map(|_| string("FSReqCallback")));
    array_new(resources)
}

fn proc_stat_fields() -> Option<Vec<String>> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let command_end = stat.rfind(')')?;
    Some(
        stat.get(command_end + 2..)?
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    )
}

fn proc_stat_value(index: usize) -> f64 {
    proc_stat_fields()
        .and_then(|fields| fields.get(index)?.parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn proc_status_value(name: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                let rest = line.strip_prefix(name)?.trim_start_matches(':').trim();
                rest.split_whitespace().next()?.parse::<f64>().ok()
            })
        })
        .unwrap_or(0.0)
}

#[cfg(windows)]
pub fn process_cpu_usage() -> (f64, f64) {
    use winsafe::{FILETIME, HPROCESS, prelude::kernel_Hprocess};
    let mut user = FILETIME::default();
    let mut kernel = FILETIME::default();
    HPROCESS::GetCurrentProcess()
        .GetProcessTimes(
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut kernel,
            &mut user,
        )
        .expect("GetProcessTimes for the current process");
    let us = |t: FILETIME| {
        (((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) / 10) as f64
    };
    (us(user), us(kernel))
}

#[cfg(not(windows))]
pub fn process_cpu_usage() -> (f64, f64) {
    (process_cpu_user(), process_cpu_system())
}

pub fn process_cpu_user() -> f64 {
    proc_stat_value(11) * 10_000.0
}

pub fn process_cpu_system() -> f64 {
    proc_stat_value(12) * 10_000.0
}

pub fn process_thread_cpu_user() -> f64 {
    process_cpu_user()
}

pub fn process_thread_cpu_system() -> f64 {
    process_cpu_system()
}

pub fn process_cpu_prev_validate(user: f64, system: f64) {
    for (name, value) in [("user", user), ("system", system)] {
        if !value.is_finite() || value < 0.0 {
            throw_value(JsError {
                identity: Rc::new(()),
                name: "RangeError".to_owned(),
                message: format!(
                    "The property 'prevValue.{name}' is invalid. Received {}",
                    format_number(value)
                ),
                code: Some("ERR_INVALID_ARG_VALUE".to_owned()),
                cause: None,
                dom: None,
            });
        }
    }
}

pub fn process_rusage(index: f64) -> f64 {
    match index as i32 {
        0 => process_cpu_user(),
        1 => process_cpu_system(),
        2 => {
            let linux_high_water = proc_status_value("VmHWM");
            if linux_high_water > 0.0 {
                linux_high_water
            } else {
                std::process::Command::new("ps")
                    .args(["-o", "rss=", "-p"])
                    .arg(std::process::id().to_string())
                    .output()
                    .ok()
                    .filter(|output| output.status.success())
                    .and_then(|output| String::from_utf8(output.stdout).ok())
                    .and_then(|rss| rss.trim().parse::<f64>().ok())
                    .unwrap_or(0.0)
            }
        }
        6 => proc_stat_value(7),
        7 => proc_stat_value(9),
        14 => proc_status_value("voluntary_ctxt_switches"),
        15 => proc_status_value("nonvoluntary_ctxt_switches"),
        _ => 0.0,
    }
}

fn read_memory_number(path: &str) -> f64 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|value| value.split_whitespace().next()?.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(0.0)
}

pub fn process_constrained_memory() -> f64 {
    let v2 = read_memory_number("/sys/fs/cgroup/memory.max");
    if v2 > 0.0 {
        v2
    } else {
        read_memory_number("/sys/fs/cgroup/memory/memory.limit_in_bytes")
    }
}

pub fn process_available_memory() -> f64 {
    let host_available = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            info.lines().find_map(|line| {
                let rest = line.strip_prefix("MemAvailable:")?.trim();
                rest.split_whitespace().next()?.parse::<f64>().ok()
            })
        })
        .map_or(0.0, |kilobytes| kilobytes * 1024.0);
    let constrained = process_constrained_memory();
    if constrained > 0.0 {
        let used = read_memory_number("/sys/fs/cgroup/memory.current");
        host_available.min((constrained - used).max(0.0))
    } else {
        host_available
    }
}

pub fn run_event_loop() {
    let _ = run_event_loop_with_first_checkpoint(true, || false);
}

/// Resume native work after a JavaScript exception delivered to a process listener.
/// Panics other than JavaScript throws, and throws from the listener itself,
/// continue unwinding to the caller.
pub fn run_event_loop_with_uncaught_handler(mut handler: impl FnMut(Caught)) {
    let mut first = true;
    loop {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_event_loop_with_first_checkpoint(first, || false)
        }));
        match result {
            Ok(_) => break,
            Err(payload) => {
                EVENT_PHASE.with(|phase| phase.set(0));
                handler(caught_from_panic(payload));
                first = false;
            }
        }
    }
}

pub fn run_event_loop_commonjs() {
    let _ = run_event_loop_with_first_checkpoint(false, || false);
}

/// Drive native work until `stop` observes its target condition or the loop
/// has no referenced work left. Island await uses this to let a Boa promise
/// consume the same socket/timer phases as compiled promises.
#[cfg(feature = "island-eval")]
fn run_event_loop_until(stop: impl FnMut() -> bool) -> bool {
    run_event_loop_with_first_checkpoint(true, stop)
}

fn run_event_loop_with_first_checkpoint(
    skip_initial_ticks: bool,
    mut stop: impl FnMut() -> bool,
) -> bool {
    let mut turn = EVENT_TURN.with(Cell::get);
    let mut first_checkpoint = skip_initial_ticks;
    let mut stopped = false;
    loop {
        if stop() {
            stopped = true;
            break;
        }
        EVENT_TURN.with(|current| current.set(turn));
        // Between callbacks no user borrow is live, so this is the safe
        // point where accumulated drop candidates may be traced.
        collect_cycles_if_pressured();
        let skip_ticks = std::mem::replace(&mut first_checkpoint, false);
        if !skip_ticks {
            let next_tick = NEXT_TICKS.with(|tasks| tasks.borrow_mut().pop_front());
            if let Some(next_tick) = next_tick {
                EVENT_PHASE.with(|phase| phase.set(4));
                next_tick();
                continue;
            }
        }
        let mut microtask = MICROTASKS.with(|tasks| tasks.borrow_mut().pop_front());
        if microtask.is_some() {
            while let Some(callback) = microtask {
                EVENT_PHASE.with(|phase| phase.set(3));
                callback();
                collect_cycles_if_pressured();
                microtask = MICROTASKS.with(|tasks| tasks.borrow_mut().pop_front());
            }
            if promise_entry_failed() {
                break;
            }
            continue;
        }
        if skip_ticks && NEXT_TICKS.with(|tasks| !tasks.borrow().is_empty()) {
            continue;
        }

        if native_module_dispatch_one() {
            // Imports already queued in this loader turn begin evaluation
            // before Promise reactions resume their callers. Each module may
            // enqueue microtasks; those run at the following checkpoint.
            while native_module_dispatch_one() {
                collect_cycles_if_pressured();
            }
            continue;
        }

        #[cfg(feature = "island-v8")]
        {
            v8_run_checkpoint();
            if MICROTASKS.with(|tasks| !tasks.borrow().is_empty())
                || NEXT_TICKS.with(|tasks| !tasks.borrow().is_empty())
            {
                continue;
            }
        }

        let mut promise_check = PROMISE_CHECKS.with(|checks| checks.borrow_mut().pop_front());
        if promise_check.is_some() {
            while let Some(check) = promise_check {
                check();
                collect_cycles_if_pressured();
                promise_check = PROMISE_CHECKS.with(|checks| checks.borrow_mut().pop_front());
            }
            if had_unhandled_rejection() {
                break;
            }
            continue;
        }

        #[cfg(feature = "island-v8")]
        {
            v8_report_unhandled_rejections();
            if had_unhandled_rejection() {
                break;
            }
        }

        if bun_files_dispatch_one() {
            continue;
        }
        if fs_renames_dispatch_one() {
            continue;
        }
        if fs_watchers_dispatch_one() {
            continue;
        }
        if process_signals_dispatch_one() {
            continue;
        }
        if stdin_dispatch_one() {
            continue;
        }
        if loop_net_dispatch_one() {
            continue;
        }
        if dgram_dispatch_one() {
            continue;
        }
        if child_streams_dispatch_one() {
            continue;
        }
        if child_writers_dispatch_one() {
            continue;
        }
        if child_ipc_dispatch_one() {
            continue;
        }
        let has_referenced_work = TIMER_TASKS
            .with(|tasks| tasks.borrow().iter().any(|task| task.referenced))
            || IMMEDIATE_TASKS.with(|tasks| tasks.borrow().iter().any(|task| task.referenced))
            || async_work_pending()
            || fs_renames_pending()
            || bun_files_pending()
            || fs_watchers_pending()
            || stdin_pending()
            || children_referenced_pending()
            || children_failed_pending()
            || child_streams_pending()
            || child_writers_pending()
            || child_ipc_pending()
            || loop_net_pending()
            || dgram_pending()
            || ffi_foreign_pending();
        if !has_referenced_work {
            break;
        }
        if children_dispatch_one() {
            continue;
        }

        let now = std::time::Instant::now();
        let timer = TIMER_TASKS.with(|tasks| {
            let mut tasks = tasks.borrow_mut();
            let index = tasks
                .iter()
                .enumerate()
                .filter(|(_, task)| task.turn <= turn)
                .min_by_key(|(_, task)| (task.due, task.id))
                .and_then(|(index, task)| (task.due <= now).then_some(index))?;
            Some(tasks.swap_remove(index))
        });
        if let Some(mut timer) = timer {
            EVENT_PHASE.with(|phase| phase.set(1));
            FIRING_TIMER_ID.with(|id| id.set(timer.id));
            FIRING_TIMER_REFRESHED.with(|refreshed| refreshed.set(false));
            FIRING_TIMER_CLEARED.with(|cleared| cleared.set(false));
            FIRING_TIMER_REFERENCED.with(|referenced| referenced.set(timer.referenced));
            let outcome =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (timer.callback)()));
            let refreshed = FIRING_TIMER_REFRESHED.with(|refreshed| refreshed.get());
            let cleared = FIRING_TIMER_CLEARED.with(|cleared| cleared.get());
            timer.referenced = FIRING_TIMER_REFERENCED.with(|referenced| referenced.get());
            FIRING_TIMER_ID.with(|id| id.set(0));
            if !cleared && (timer.repeat || refreshed) {
                timer.turn = turn + 1;
                timer.due = std::time::Instant::now() + timer.delay;
                TIMER_TASKS.with(|tasks| tasks.borrow_mut().push(timer));
            }
            if let Err(payload) = outcome {
                std::panic::resume_unwind(payload);
            }
            continue;
        }

        // The poll phase comes between the timers and the immediates.
        if async_work_dispatch_one(turn) {
            continue;
        }

        let immediate = IMMEDIATE_TASKS.with(|tasks| {
            let mut tasks = tasks.borrow_mut();
            let index = tasks
                .iter()
                .enumerate()
                .filter(|(_, task)| task.turn <= turn)
                .min_by_key(|(_, task)| task.id)
                .map(|(index, _)| index)?;
            Some(tasks.swap_remove(index))
        });
        if let Some(immediate) = immediate {
            EVENT_PHASE.with(|phase| phase.set(2));
            (immediate.callback)();
            continue;
        }

        if ffi_foreign_dispatch_one() {
            continue;
        }

        EVENT_PHASE.with(|phase| phase.set(0));
        let has_future_turn = TIMER_TASKS
            .with(|tasks| tasks.borrow().iter().any(|task| task.turn > turn))
            || IMMEDIATE_TASKS.with(|tasks| tasks.borrow().iter().any(|task| task.turn > turn))
            || async_work_pending();
        if has_future_turn {
            turn = turn
                .checked_add(1)
                .expect("js-rust: exhausted event-loop turns");
            continue;
        }
        let next_due = TIMER_TASKS.with(|tasks| {
            tasks
                .borrow()
                .iter()
                .filter(|task| task.turn <= turn)
                .map(|task| task.due)
                .min()
        });
        let next_due = next_due.into_iter().chain(process_signal_deadline()).min();
        if bun_files_pending() {
            // Other IO sources retain a chance to dispatch while a file read
            // runs; timers above have already received their normal turn.
            let wait = event_loop_wait_timeout(next_due, true)
                .unwrap_or(std::time::Duration::from_millis(1));
            bun_files_wait(wait);
            continue;
        }
        if ffi_foreign_pending() {
            let wait = event_loop_wait_timeout(
                next_due,
                loop_net_pending()
                    || dgram_pending()
                    || children_referenced_pending()
                    || child_streams_pending()
                    || child_writers_pending()
                    || child_ipc_pending(),
            );
            ffi_foreign_wait(wait);
            continue;
        }
        if fs_renames_pending() {
            let wait =
                next_due.and_then(|due| due.checked_duration_since(std::time::Instant::now()));
            fs_renames_wait(wait);
            continue;
        }
        if fs_watchers_pending() {
            let wait =
                next_due.and_then(|due| due.checked_duration_since(std::time::Instant::now()));
            fs_watchers_wait(wait);
            continue;
        }
        if stdin_pending() {
            let wait = event_loop_wait_timeout(
                next_due,
                loop_net_pending()
                    || dgram_pending()
                    || children_referenced_pending()
                    || child_streams_pending()
                    || child_writers_pending()
                    || child_ipc_pending(),
            );
            stdin_wait(wait);
            continue;
        }
        if loop_net_pending() {
            let wait =
                next_due.and_then(|due| due.checked_duration_since(std::time::Instant::now()));
            loop_net_wait(wait);
            continue;
        }
        if dgram_pending() {
            let wait =
                next_due.and_then(|due| due.checked_duration_since(std::time::Instant::now()));
            dgram_wait(wait);
            continue;
        }
        if children_referenced_pending()
            || child_streams_pending()
            || child_writers_pending()
            || child_ipc_pending()
        {
            let wait =
                next_due.and_then(|due| due.checked_duration_since(std::time::Instant::now()));
            children_wait(wait);
            continue;
        }
        let Some(next_due) = next_due else { break };
        if let Some(wait) = next_due.checked_duration_since(std::time::Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    EVENT_PHASE.with(|phase| phase.set(0));
    EVENT_TURN.with(|turn| turn.set(0));
    stopped || stop()
}

#[doc(hidden)]
pub fn live_heap_objects() -> usize {
    LIVE_NODES.with(Cell::get)
}
