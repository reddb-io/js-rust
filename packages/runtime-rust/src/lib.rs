#![forbid(unsafe_code)]

use chrono::{Datelike, Local, TimeZone, Timelike};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::ManuallyDrop;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

mod date_value;
pub use date_value::*;
mod bigint;
pub use bigint::*;

mod class_objects;
mod ordinary_descriptors;
mod ordinary_objects;
mod property_descriptors;
mod symbols;
mod url_values;
mod windows_console;

pub use class_objects::*;
pub use ordinary_descriptors::*;
pub use ordinary_objects::*;
pub use property_descriptors::*;
pub use symbols::*;
pub use url_values::*;
pub use windows_console::*;

static PROCESS_START: OnceLock<std::time::Instant> = OnceLock::new();

mod js_string;
pub use js_string::{JsString, JsStringBuilder, JsStringSource, StringUnits, Utf16Units};

include!("regex.rs");
include!("clock_and_date.rs");
include!("date_components.rs");
include!("heap.rs");
include!("weak_maps.rs");
include!("live_refs.rs");
include!("diagnostics_channel.rs");
include!("async_local_storage.rs");
include!("process_signals.rs");
include!("event_loop.rs");
include!("promises.rs");
include!("promise_properties.rs");
include!("promise_all_tuple.rs");
include!("promise_views.rs");
include!("native_module.rs");
include!("module_resolve.rs");
include!("stdin.rs");
include!("terminal.rs");
include!("readline.rs");
include!("generators.rs");
include!("errors.rs");
include!("error_stacks.rs");
include!("ffi_callbacks.rs");
include!("ffi_foreign.rs");
#[cfg(all(feature = "island-eval", feature = "island-v8"))]
compile_error!(
    "reddb-io-js-rust-runtime: island-eval (boa) and island-v8 are mutually exclusive island engines"
);
#[cfg(feature = "island-eval")]
include!("island_string.rs");
#[cfg(feature = "island-eval")]
include!("island_boundary.rs");
#[cfg(any(feature = "island-eval", feature = "island-v8"))]
include!("island_tables.rs");
#[cfg(feature = "island-eval")]
include!("island_modules.rs");
#[cfg(feature = "island-eval")]
include!("island_host.rs");
#[cfg(feature = "island-eval")]
include!("island_host_io.rs");
#[cfg(feature = "island-eval")]
include!("island_host_net.rs");
#[cfg(feature = "island-eval")]
include!("island_host_child.rs");
#[cfg(feature = "island-eval")]
include!("island_host_http.rs");
#[cfg(feature = "island-eval")]
include!("island_fetch.rs");
#[cfg(feature = "island-eval")]
include!("island_eval.rs");
#[cfg(feature = "island-eval")]
include!("island_host_functions.rs");
#[cfg(feature = "island-eval")]
include!("island_promise.rs");
#[cfg(feature = "sqlite")]
include!("sqlite.rs");
#[cfg(all(feature = "island-eval", feature = "sqlite"))]
include!("island_host_sqlite.rs");
#[cfg(feature = "island-v8")]
include!("v8_island.rs");
#[cfg(feature = "island-v8")]
include!("v8_host.rs");
#[cfg(feature = "island-v8")]
include!("v8_host_net.rs");
include!("inspect.rs");
include!("inspect_values.rs");
include!("assert_messages.rs");
include!("assert_shapes.rs");
include!("arrays.rs");
include!("array_sparse.rs");
include!("array_indexed.rs");
include!("array_views.rs");
include!("bytes.rs");
include!("bytes_encoding.rs");
include!("zlib.rs");
include!("zlib_context.rs");
include!("text_decoder.rs");
include!("md5.rs");
include!("crypto.rs");
include!("crypto_one_shot.rs");
include!("wasm.rs");
include!("collections.rs");
include!("map_views.rs");
include!("event_emitter.rs");
include!("event_target.rs");
include!("readable.rs");
include!("writable.rs");
include!("duplex.rs");
include!("transform.rs");
include!("strings_and_process.rs");
include!("bun_which.rs");
include!("bun_file.rs");
include!("bun_write.rs");
include!("string_utf16_ops.rs");
include!("number_parse.rs");
include!("target_config.rs");
include!("string_search.rs");
include!("querystring.rs");
include!("os.rs");
include!("filesystem.rs");
include!("filesystem_windows.rs");
include!("filesystem_write.rs");
include!("filesystem_realpath.rs");
include!("filesystem_open_numeric.rs");
include!("filesystem_dirent.rs");
include!("filesystem_whole_file.rs");
include!("fs_watch.rs");
include!("assets.rs");
include!("child_environment.rs");
include!("child_self_invocation.rs");
include!("child_process_and_paths.rs");
include!("child_stream.rs");
include!("child_writer.rs");
include!("child_ipc.rs");
include!("child_process_async.rs");
include!("child_exec_file.rs");
include!("exec_file_arguments.rs");
include!("bun_spawn.rs");
include!("bun_pipe.rs");
include!("schema.rs");
include!("json_schema.rs");
include!("effect.rs");
include!("effect_payload.rs");
include!("effect_reference.rs");
include!("effect_iteration.rs");
include!("effect_failure.rs");
include!("effect_context.rs");
include!("effect_runners.rs");
include!("effect_latch.rs");
include!("effect_refs.rs");
include!("effect_state.rs");
include!("effect_pubsub.rs");
include!("effect_sql.rs");
include!("effect_http.rs");
include!("windows_paths.rs");
include!("json.rs");
include!("toml.rs");
include!("json_parser.rs");
include!("json_parse_source.rs");
include!("native_json.rs");
include!("native_delete.rs");
include!("raw_json.rs");
include!("number_format.rs");
include!("numeric_ops.rs");
include!("network_listener.rs");
include!("network.rs");
include!("dns.rs");
include!("dgram.rs");
include!("network_wait.rs");
include!("dgram_wait.rs");
include!("http_framing.rs");
include!("http.rs");
include!("http_request.rs");
include!("http_server.rs");
include!("http_client.rs");
include!("abort.rs");
include!("fetch.rs");
include!("fetch_stream_body.rs");
include!("fetch_reader.rs");
include!("web_stream.rs");
include!("web_stream_from.rs");
include!("web_text_decoder_stream.rs");
include!("http_agent.rs");
include!("tls_ca.rs");
include!("tls_client.rs");
include!("tls_socket.rs");
include!("tls_peer_certificate.rs");
include!("tls_server.rs");
include!("util_parse_args.rs");

#[cfg(test)]
mod tests {
    use super::*;

    include!("tests/support.rs");
    include!("bun_which.test.rs");
    include!("bun_file.test.rs");
    include!("bun_write.test.rs");
    include!("bun_spawn.test.rs");
    include!("bun_pipe.test.rs");
    include!("tests/target_config.rs");
    include!("tests/generators.rs");
    include!("tests/array_holes.rs");
    #[cfg(feature = "sqlite")]
    include!("tests/sqlite_handles.rs");
    include!("tests/web_and_platform.rs");
    include!("numeric_ops.test.rs");
    include!("regex.test.rs");
    include!("tests/event_loop_order.rs");
    include!("tests/crypto.rs");
    include!("tests/crypto_sign.rs");
    include!("tests/wasm.rs");
    include!("tests/language_and_heap.rs");
    include!("string_repeat.test.rs");
    include!("error_string.test.rs");
    include!("promise_views.test.rs");
    include!("promise_traced_reactions.test.rs");
    include!("promise_properties.test.rs");
    include!("promises.test.rs");
    include!("promise_all_tuple.test.rs");
    include!("dns.test.rs");
    include!("array_views.test.rs");
    include!("array_push.test.rs");
    include!("array_indexed.test.rs");
    include!("array_sparse.test.rs");
    include!("filesystem_windows.test.rs");
    include!("filesystem_realpath.test.rs");
    include!("filesystem_stat.test.rs");
    include!("readline.test.rs");
    include!("tests/heap_pressure.rs");
    include!("effect_state.test.rs");
    include!("effect_iteration.test.rs");
    include!("effect_pubsub.test.rs");
    include!("effect_failure.test.rs");
    include!("effect_context.test.rs");
    include!("effect_runners.test.rs");
    include!("effect_reference.test.rs");
    include!("effect_payload.test.rs");
    include!("filesystem_open_numeric.test.rs");
    include!("filesystem_append.test.rs");
    include!("tests/text_decoder.rs");
    include!("tests/windows_paths.rs");
    include!("tests/querystring.rs");
    include!("tests/zlib.rs");
    include!("tests/inspect.rs");
    include!("tests/net_and_http.rs");
    include!("network.test.rs");
    include!("tests/http_framing.rs");
    include!("tests/fetch_reader.rs");
    include!("web_stream.test.rs");
    include!("web_stream_from.test.rs");
    include!("web_text_decoder_stream.test.rs");
    include!("native_module.test.rs");
    include!("json_parse_source.test.rs");
    include!("collections.test.rs");
    include!("map_views.test.rs");
    include!("error_stacks.test.rs");
    include!("tests/dgram.rs");
    include!("tests/child_process.rs");
    include!("child_environment.test.rs");
    include!("child_self_invocation.test.rs");
    include!("child_process_windows.test.rs");
    include!("child_writer.test.rs");
    include!("tests/tls.rs");
    #[cfg(any(feature = "island-eval", feature = "island-v8"))]
    include!("island_import_eval.test.rs");
    #[cfg(feature = "island-eval")]
    include!("tests/island_modules.rs");
    #[cfg(feature = "island-eval")]
    include!("tests/island_boundary.rs");
}
