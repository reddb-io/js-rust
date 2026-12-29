use super::*;

/// The stream classes of `stream`, `fs` and `zlib`. A program has all of them
/// or none, as native classes named `native_builtin_<name>`.
pub const STREAM_CLASSES: [&str; 15] = [
    "Readable",
    "Writable",
    "Duplex",
    "Transform",
    "PassThrough",
    "ReadStream",
    "WriteStream",
    "Zlib",
    "Deflate",
    "Inflate",
    "Gzip",
    "Gunzip",
    "DeflateRaw",
    "InflateRaw",
    "Unzip",
];

/// Whether `module.member` is a function that creates a stream or takes one:
/// a program that calls it has the stream classes.
pub fn uses_streams(module: &str, member: &str) -> bool {
    match module {
        "fs" => matches!(member, "createReadStream" | "createWriteStream"),
        "zlib" => member
            .strip_prefix("create")
            .is_some_and(|class| STREAM_CLASSES.contains(&class)),
        _ => stream_module(module) && hosted_function(module, member),
    }
}

pub(super) fn apis() -> Vec<Api> {
    [
        (
            "pipeline",
            "Pipes streams, iterables and functions over them, destroys every stream when one fails, and calls back with the first error or the value of a last function; Duplex.from bodies and web writables throw JSR1031",
            &["tests/corpus/5451-stream-pipeline/main.ts"] as &'static [&'static str],
        ),
        (
            "finished",
            "Watches a native Node stream or a WHATWG byte stream and calls back once, after end, close, cancel or an error; returns the function that stops watching",
            &["tests/corpus/rust-native-stream-finished-web/main.ts"],
        ),
        ("isDisturbed", STATE, &["tests/corpus/5359-stream-state-queries/main.ts"]),
        ("isErrored", STATE, &["tests/corpus/5359-stream-state-queries/main.ts"]),
        ("isReadable", STATE, &["tests/corpus/5359-stream-state-queries/main.ts"]),
        ("isDestroyed", STATE, &["tests/corpus/5359-stream-state-queries/main.ts"]),
    ]
    .into_iter()
    .map(|(member, contract, evidence)| {
        Api::special(
            "stream",
            member,
            Access::Call,
            "dyn.moduleConstant",
            "native_node_function_call",
            contract,
            evidence,
        )
    })
    .collect()
}
const STATE: &str = "State query for native Node streams and WHATWG byte streams; a value that is no stream answers false or null";
