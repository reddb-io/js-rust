use super::*;

/// `worker_threads` facts that hold for a native binary: it runs only on its
/// main thread (Node reports thread id 0 there). Constructing a `Worker`
/// remains refused.
pub(super) fn apis() -> Vec<Api> {
    let mut entries = Vec::new();
    let mut is_main_thread = Api::native(
        "worker_threads",
        "isMainThread",
        Lowering::Property,
        vec![call!(
            "worker_threads.isMainThread",
            [],
            Bool,
            "worker_is_main_thread"
        )],
        "A native binary executes on its main thread only",
        &["tests/corpus/rust-native-worker-threads-main/main.cjs"],
    );
    is_main_thread.access = Access::Property;
    entries.push(is_main_thread);
    let mut thread_id = Api::native(
        "worker_threads",
        "threadId",
        Lowering::Property,
        vec![call!(
            "worker_threads.threadId",
            [],
            Type::F64,
            "worker_thread_id"
        )],
        "The main thread's id, 0 as in Node",
        &["tests/corpus/rust-native-worker-threads-main/main.cjs"],
    );
    thread_id.access = Access::Property;
    entries.push(thread_id);
    entries
}
