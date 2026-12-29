//! Native API contracts and their typed IR -> Rust bindings.
//! Module recognition, source API identity and internal operations are separate.
use crate::ir::Type;
use serde::Serialize;

pub fn strings() -> Type {
    Type::Array {
        elem: Box::new(Type::String),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "symbol", rename_all = "kebab-case")]
pub enum Implementation {
    Runtime(&'static str),
    NativeHelper(&'static str),
    /// Emitted by a typed backend module because the operation works on the
    /// generated program's owning NativeValue representation.
    Emitter(&'static str),
    FloatMethod(&'static str),
    FloatBinaryMethod(&'static str),
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Builtin {
    pub ir: &'static str,
    pub args: Vec<Type>,
    pub result: Type,
    pub implementation: Implementation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    NativePartial,
    Planned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Access {
    Call,
    Property,
    Construct,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lowering {
    Direct,
    Primitive,
    PathVariadic,
    PathBasename,
    Directory,
    Copy,
    AppendFile,
    WriteFile,
    Remove,
    ReadFile,
    ReadDirectory,
    Glob,
    Descriptor,
    Zlib,
    Buffer,
    Property,
    Special,
    Unported,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecialBinding {
    ir: &'static str,
    runtime: &'static str,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Api {
    pub module: &'static str,
    pub member: &'static str,
    pub stage: Stage,
    pub access: Access,
    pub lowering: Lowering,
    pub operations: Vec<Builtin>,
    pub runtime_candidates: &'static [&'static str],
    pub special: Option<SpecialBinding>,
    pub contract: &'static str,
    pub evidence: &'static [&'static str],
}
impl Api {
    fn native(
        module: &'static str,
        member: &'static str,
        lowering: Lowering,
        operations: Vec<Builtin>,
        contract: &'static str,
        evidence: &'static [&'static str],
    ) -> Self {
        Self {
            module,
            member,
            stage: Stage::NativePartial,
            access: Access::Call,
            lowering,
            operations,
            runtime_candidates: &[],
            special: None,
            contract,
            evidence,
        }
    }
    fn special(
        module: &'static str,
        member: &'static str,
        access: Access,
        ir: &'static str,
        runtime: &'static str,
        contract: &'static str,
        evidence: &'static [&'static str],
    ) -> Self {
        Self {
            module,
            member,
            stage: Stage::NativePartial,
            access,
            lowering: Lowering::Special,
            operations: vec![],
            runtime_candidates: &[],
            special: Some(SpecialBinding { ir, runtime }),
            contract,
            evidence,
        }
    }
}
macro_rules! call {
    ($ir:literal, [$($arg:expr),*], $result:expr, $runtime:literal) => {
        Builtin { ir: $ir, args: vec![$($arg),*], result: $result, implementation: Implementation::Runtime($runtime) }
    };
}
use Type::{Bool, String};
mod assertions;
mod asset;
mod buffer;
mod bun;
mod bun_ffi;
mod child_process;
mod crypto;
mod dgram;
mod diagnostics;
mod dns;
mod events;
mod fetch;
mod filesystem;
pub use filesystem::{FS_FUNCTIONS, fs_function};
pub use stream::{STREAM_CLASSES, uses_streams};
mod functions;
pub use functions::{GLOBAL_MEMBERS, NODE_FUNCTIONS};
mod http;
mod math;
mod module;
mod net;
mod node_exports;
mod number;
mod path;
mod platform;
mod process;
mod querystring;
mod readline;
mod sqlite;
mod stream;
mod string;
mod string_decoder;
#[cfg(test)]
mod tests;
mod util;
mod worker_threads;
mod zlib;

pub fn apis() -> &'static [Api] {
    static APIS: std::sync::OnceLock<Vec<Api>> = std::sync::OnceLock::new();
    APIS.get_or_init(|| {
        [
            math::apis(),
            net::apis(),
            dgram::apis(),
            asset::apis(),
            assertions::apis(),
            number::apis(),
            string::apis(),
            string_decoder::apis(),
            stream::apis(),
            buffer::apis(),
            path::apis(),
            platform::apis(),
            filesystem::apis(),
            http::apis(),
            process::apis(),
            worker_threads::apis(),
            module::apis(),
            querystring::apis(),
            readline::apis(),
            sqlite::apis(),
            crypto::apis(),
            diagnostics::apis(),
            dns::apis(),
            events::apis(),
            bun::apis(),
            bun_ffi::apis(),
            child_process::apis(),
            util::apis(),
            zlib::apis(),
        ]
        .into_iter()
        .flatten()
        .collect()
    })
}
pub fn source(module: &str, member: &str) -> Option<&'static Api> {
    entry(module, member)
        .filter(|api| api.stage == Stage::NativePartial && api.access == Access::Call)
}
pub fn direct_value_members(module: &str) -> Vec<&'static str> {
    apis()
        .iter()
        .filter(|api| {
            api.module == module
                && api.stage == Stage::NativePartial
                && api.access == Access::Call
                && api.lowering == Lowering::Direct
                && api.operations.len() == 1
        })
        .map(|api| api.member)
        .collect()
}
/// The modules whose functions work on Node streams.
pub fn stream_module(module: &str) -> bool {
    matches!(module, "stream" | "stream/consumers" | "stream/promises")
}
/// These util calls accept one packed list of arguments and return text.
pub fn util_text_function(module: &str, member: &str) -> bool {
    module == "util" && matches!(member, "inspect" | "format" | "formatWithOptions")
}
/// Functions that are one value of the runtime, complete with their properties.
pub fn hosted_function(module: &str, member: &str) -> bool {
    match module {
        "fs" => fs_function(member),
        _ => util_text_function(module, member) || functions::node_function(module, member),
    }
}
/// Every callable member a builtin module's API table names, in table order.
/// Methods of the module's objects are spelled with a `%`.
pub fn call_members(module: &str) -> Vec<&'static str> {
    let mut members = Vec::new();
    for api in apis() {
        if api.module == module
            && api.access == Access::Call
            && !api.member.starts_with('%')
            && !members.contains(&api.member)
        {
            members.push(api.member);
        }
    }
    members
}
const NODE_VALUES: &str = include_str!("builtins/node_values.txt");

/// The members Node's module has, in Node's order. See the generated table for
/// the spelling.
pub fn node_exports(module: &str) -> Option<&'static str> {
    node_exports::EXPORTS
        .iter()
        .find(|(name, _)| *name == module)
        .map(|(_, members)| *members)
}
/// The recorded constant objects of a module, in the generated text form.
pub fn node_values(module: &str) -> std::string::String {
    // Both file system modules export one constants object.
    let module = if module == "fs/promises" {
        "fs"
    } else {
        module
    };
    let mut selected = false;
    let mut values = std::string::String::new();
    for line in NODE_VALUES.lines() {
        if let Some(path) = line
            .strip_prefix('[')
            .and_then(|line| line.split(']').next())
        {
            selected = path == module
                || path
                    .strip_prefix(module)
                    .is_some_and(|rest| rest.starts_with('.'));
        }
        if selected && !line.is_empty() {
            values.push_str(line);
            values.push('\n');
        }
    }
    values
}
/// Whether a module member is a constant with a natively known value.
pub fn node_constant(module: &str, member: &str) -> bool {
    match (module, member) {
        ("events", "errorMonitor" | "captureRejectionSymbol")
        | ("os", "EOL" | "devNull")
        | ("zlib" | "fs/promises", "constants") => true,
        ("fs/promises", _) => false,
        ("zlib", _) if member.starts_with("Z_") => node_exports(module).is_some_and(|members| {
            members
                .split(' ')
                .any(|name| name.trim_matches(['-', '=']) == member)
        }),
        _ => node_values(module)
            .lines()
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .any(|line| line.split_once('=').is_some_and(|(name, _)| name == member)),
    }
}
/// Data members of a module that lower to a native read without arguments.
pub fn property_members(module: &str) -> Vec<&'static str> {
    apis()
        .iter()
        .filter(|api| {
            api.module == module
                && api.stage == Stage::NativePartial
                && api.access == Access::Property
                && api
                    .operations
                    .first()
                    .is_some_and(|operation| operation.args.is_empty())
        })
        .map(|api| api.member)
        .collect()
}
pub fn entry(module: &str, member: &str) -> Option<&'static Api> {
    apis()
        .iter()
        .find(|api| api.module == module && api.member == member)
}
pub fn get(module: &str, member: &str) -> Option<Builtin> {
    source(module, member)?.operations.first().cloned()
}
pub fn property(module: &str, member: &str) -> Option<Builtin> {
    apis()
        .iter()
        .find(|api| {
            api.module == module
                && api.member == member
                && api.stage == Stage::NativePartial
                && api.access == Access::Property
        })?
        .operations
        .first()
        .cloned()
}
pub fn by_ir(name: &str) -> Option<Builtin> {
    apis()
        .iter()
        .flat_map(|api| &api.operations)
        .find(|op| op.ir == name)
        .cloned()
        .or_else(|| {
            math::internal()
                .into_iter()
                .chain(buffer::internal())
                .chain(crypto::internal())
                .chain(fetch::internal())
                .chain(filesystem::internal())
                .chain(path::internal())
                .chain(platform::internal())
                .chain(string::internal())
                .find(|op| op.ir == name)
        })
}
/// An implementation inventory, not a complete Node/Bun compatibility matrix.
pub fn manifest() -> serde_json::Value {
    let strings = crate::string_builtins::OPERATIONS.iter().map(|op| serde_json::json!({
        "module": "String.prototype", "member": op.method, "stage": "native-partial",
        "access": if op.method == "length" { "property" } else { "call" },
        "irNode": "StringIntrinsic", "runtime": op.runtime,
        "args": op.args.iter().map(|arg| arg.ty()).collect::<Vec<_>>(), "result": op.result,
        "contract": "Represented string receiver; eager primitive conversion with registered defaults; object coercion and iterable spreads refused",
        "evidence": ["tests/corpus/rust-native-primitives/strings.ts", "tests/corpus/rust-native-primitives/utf16.ts"]
    })).collect::<Vec<_>>();
    serde_json::json!({"schemaVersion": 1, "engine": "none", "fallback": false,
        "nodeOracle": "24.15.0", "bunOracle": null,
        "scope": "Tracked native API families only. Planned entries are not supported. The Node compatibility census remains in internal/compatibility.",
        "apis": apis(), "stringIntrinsics": strings})
}

pub fn module(name: &str) -> Option<&'static str> {
    if name == "bun:sqlite" {
        return Some("bun:sqlite");
    }
    if name == "node:sqlite" {
        return Some("node:sqlite");
    }
    if name == "bun:ffi" {
        return Some("bun:ffi");
    }
    // better-sqlite3 is a C++ addon; its API is provided natively on the
    // runtime's SQLite (maintainer decision 2026-11-28).
    if name == "better-sqlite3" {
        return Some("better-sqlite3");
    }
    let name = name.strip_prefix("node:").unwrap_or(name);
    match name {
        "path" if cfg!(windows) => Some("path/win32"),
        "path" | "path/posix" => Some("path"),
        "path/win32" => Some("path/win32"),
        "fs" => Some("fs"),
        "os" => Some("os"),
        "process" => Some("process"),
        // Recognition is independent of implementation. Demand lowering still
        // refuses members with no native source contract.
        "fs/promises" => Some("fs/promises"),
        "child_process" => Some("child_process"),
        "url" => Some("url"),
        _ => [
            "assert",
            "assert/strict",
            "async_hooks",
            "buffer",
            "console",
            "constants",
            "crypto",
            "dgram",
            "diagnostics_channel",
            "dns",
            "dns/promises",
            "events",
            "http",
            "http2",
            "https",
            "inspector",
            "module",
            "net",
            "perf_hooks",
            "querystring",
            "readline",
            "readline/promises",
            "stream",
            "stream/consumers",
            "stream/promises",
            "stream/web",
            "string_decoder",
            "timers",
            "timers/promises",
            "tls",
            "tty",
            "util",
            "util/types",
            "v8",
            "vm",
            "worker_threads",
            "zlib",
        ]
        .into_iter()
        .find(|module| *module == name),
    }
}
