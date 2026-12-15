use super::{binary, compiler, oracle, root, success};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn build(dir: &Path, args: &[&str]) -> Output {
    Command::new(compiler())
        .current_dir(dir)
        .arg("build")
        .args(args)
        .output()
        .unwrap()
}

fn export(dir: &Path, src: &str, dest: &str) -> serde_json::Value {
    let result = build(dir, &[src, "--output", dest]);
    success(&result);
    serde_json::from_slice(&result.stdout).unwrap()
}

// Use the exported library from a separate Rust program. This exercises
// visibility, re-exports, submodule paths, ownership and adapter signatures.
fn consume(dir: &Path, entry: &str, program: &str) -> Vec<u8> {
    let exe = binary(dir, "consumer");
    fs::write(
        dir.join("consumer.rs"),
        format!("#[path = {entry:?}]\nmod library;\n{program}"),
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let mut cmd = Command::new(rustc);
    if let Some(linker) = std::env::var_os("RUSTC_LINKER") {
        cmd.arg("-C")
            .arg(format!("linker={}", linker.to_string_lossy()));
    }
    success(
        &cmd.current_dir(dir)
            .args(["--edition=2024", "consumer.rs", "-o"])
            .arg(&exe)
            .output()
            .unwrap(),
    );
    let result = Command::new(exe).output().unwrap();
    success(&result);
    result.stdout
}

#[test]
fn library_exports_match_node_in_both_layouts() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let corpus = root().join("tests/corpus/rust-native-rewrite");
    for name in ["main.mjs", "library.mjs", "numbers.mjs"] {
        fs::copy(corpus.join(name), dir.join(name)).unwrap();
    }
    let reference = Command::new(oracle())
        .current_dir(dir)
        .arg("main.mjs")
        .output()
        .unwrap();
    success(&reference);
    for (dest, entry, count) in [("one.rs", "one.rs", 1), ("many/*", "many/library.rs", 2)] {
        let result = export(dir, "library.mjs", dest);
        assert_eq!(result["written"], count);
        assert_eq!(result["sources"].as_array().unwrap().len(), 2);
        assert!(result["assumptions"].as_array().unwrap().len() >= 3);
        let rust = fs::read_to_string(dir.join(if count == 1 { entry } else { "many/numbers.rs" }))
            .unwrap();
        assert!(rust.contains("pub fn unused("));
        assert!(!rust.contains("js_rust_runtime"));
        assert_eq!(
            consume(
                dir,
                entry,
                r#"fn main() {
            println!("{} {} {}",library::total(20.),library::discount(50.),library::twice(4.));
        }"#
            ),
            reference.stdout
        );
    }
    assert_eq!(export(dir, "library.mjs", "many")["written"], 0);
}

#[test]
fn external_code_stays_out_and_an_adapter_is_threaded_through_local_calls() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let dep = dir.join("node_modules/rates");
    fs::create_dir_all(&dep).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"rates","types":"index.d.ts","main":"index.js"}"#,
    )
    .unwrap();
    fs::write(
        dep.join("index.d.ts"),
        "export declare function fee(x: number): number;",
    )
    .unwrap();
    fs::write(
        dep.join("index.js"),
        "exports.fee = function never_inline(x) { return x + 123456; };",
    )
    .unwrap();
    fs::write(
        dir.join("src/math.ts"),
        r#"import {fee} from "rates";
        export function subtotal(n:number) {return fee(n*2);}
        export function square(n:number) {n *= n; return n;}"#,
    )
    .unwrap();
    fs::write(
        dir.join("api.ts"),
        r#"import {subtotal} from "./src/math";
        export {square as power} from "./src/math";
        export function quote(n:number) {return subtotal(n)+1;}
        export function welcome(s:string) {return "Hi "+s.toUpperCase();}"#,
    )
    .unwrap();
    for (dest, entry) in [("api.rs", "api.rs"), ("tree/", "tree/api.rs")] {
        let result = export(dir, "api.ts", dest);
        assert_eq!(result["dependencies"], serde_json::json!(["rates"]));
        assert_eq!(result["sources"].as_array().unwrap().len(), 2);
        for file in result["files"].as_array().unwrap() {
            let rust = fs::read_to_string(file.as_str().unwrap()).unwrap();
            assert!(
                !rust.contains("never_inline")
                    && !rust.contains("123456")
                    && !rust.contains("node_modules")
            );
        }
        consume(
            dir,
            entry,
            r#"struct Rates;
            impl library::Dependencies for Rates {fn rates_fee(&self,n:f64) -> f64 {n+9.}}
            fn main(){
                assert_eq!(library::quote(&Rates,16.),42.);
                assert_eq!(library::power(5.),25.);
                assert_eq!(library::welcome("world".into()),"Hi WORLD");
            }"#,
        );
    }
    assert!(dir.join("tree/src/math.rs").is_file());
}

#[test]
fn module_edits_only_replace_intact_changed_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut entry = String::new();
    for i in 0..40 {
        let path = dir.join(format!("part{i}"));
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("math.ts"),
            format!("export function run(x:number) {{return x + {i};}}"),
        )
        .unwrap();
        entry.push_str(&format!(
            "export {{run as run{i}}} from './part{i}/math';\n"
        ));
    }
    fs::write(dir.join("api.ts"), &entry).unwrap();
    let emit = |status: &str| {
        let result = Command::new(compiler())
            .current_dir(dir)
            .args(["build", "api.ts", "--output", "separate"])
            .env("JS_RUST_TRACE_PHASES", "1")
            .env("JS_RUST_TRANSLATION_CACHE", "1")
            .output()
            .unwrap();
        success(&result);
        let trace = String::from_utf8_lossy(&result.stderr);
        assert!(trace.contains(status), "{trace}");
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    assert_eq!(emit("rewrite analysis=miss rust=miss")["written"], 41);
    assert_eq!(emit("rewrite analysis=hit rust=hit")["written"], 0);
    fs::write(
        dir.join("part19/math.ts"),
        "export function run(x:number){return x+100;}",
    )
    .unwrap();
    assert_eq!(emit("semantic modules checked=2 reused=39")["written"], 1);
    consume(
        dir,
        "separate/api.rs",
        "fn main() { assert_eq!(library::run19(1.),101.); assert_eq!(library::run39(3.),42.); }",
    );
    let api = dir.join("separate/api.rs");
    let original = fs::read(&api).unwrap();
    let edited = dir.join("separate/part39/math.rs");
    let manual = fs::read_to_string(&edited).unwrap() + "// user edit\n";
    fs::write(&edited, &manual).unwrap();
    fs::write(
        dir.join("api.ts"),
        entry.as_str().to_owned() + "export const EXTRA = 2;\n",
    )
    .unwrap();
    let result = build(dir, &["api.ts", "--output", "separate"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("edited file"));
    assert_eq!(fs::read(&api).unwrap(), original);
    assert_eq!(fs::read_to_string(&edited).unwrap(), manual);
}

#[test]
fn commonjs_scalar_code_and_known_eval_work_without_an_engine() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("ops.cjs"),
        "exports.twice = x => eval('x * ' + '2');",
    )
    .unwrap();
    fs::write(
        dir.join("api.cjs"),
        r#"const {twice: scale} = require('./ops.cjs');
        function count(s) { return s.length; }
        function accept(s) { return s.toUpperCase().includes("A"); }
        function calc(x) { if (x < 0) return 0; return scale(x); }
        module.exports = { count, accept, calc };"#,
    )
    .unwrap();
    export(dir, "api.cjs", "migrated.rs");
    let source = fs::read_to_string(dir.join("migrated.rs")).unwrap();
    assert!(!source.contains("eval("));
    consume(
        dir,
        "migrated.rs",
        r#"fn main() {
        assert_eq!(library::calc(21.),42.);
        assert_eq!(library::count("😀".into()),2.);
        assert!(library::accept("abc".into()));
    }"#,
    );
}

#[test]
fn default_binary_and_explicit_bin_preserve_neighboring_source() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("main.js"),
        "const {twice}=require('./ops.cjs'); console.log(twice(21));",
    )
    .unwrap();
    fs::write(dir.join("ops.cjs"), "exports.twice = x => x*2;").unwrap();
    fs::write(dir.join("main.rs"), "// handwritten").unwrap();
    let exe = binary(dir, "main");
    for args in [
        &["main.js"][..],
        &["main.js", "--output", "bin", "--crate-bytes", "2300000"][..],
    ] {
        let result = build(dir, args);
        success(&result);
        let result: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(result["irPath"].is_null() && result["rustPath"].is_null());
        assert_eq!(
            fs::read_to_string(dir.join("main.rs")).unwrap(),
            "// handwritten"
        );
        assert!(!dir.join("main.ir.json").exists());
        let run = Command::new(&exe).env("PATH", "").output().unwrap();
        success(&run);
        assert_eq!(run.stdout, b"42\n");
    }
    fs::write(&exe, "keep me").unwrap();
    assert!(!build(dir, &["main.js"]).status.success());
    assert_eq!(fs::read_to_string(exe).unwrap(), "keep me");
}

#[test]
fn malformed_options_type_errors_and_unsupported_code_publish_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("bad.ts"),
        "export const bad = (x:number):string => x;",
    )
    .unwrap();
    fs::write(dir.join("lib.js"), "export const ok = x=>x+1;").unwrap();
    for args in [
        &["bad.ts", "--output", "test.rs"][..],
        &["lib.js", "--output", "--release"],
        &["lib.js", "--output", "test.rs", "--out", "other"],
        &["lib.js", "--output", "test.rs", "--chunk-bytes", "12"],
        &["lib.js", "--output", "test.rs", "--emit", "rust"],
        &["lib.js", "--output", "test.rs", "--release"],
        &["lib.js", "--output", "test.rs", "--output", "other"],
        &["lib.js", "--output", "lib.js"],
    ] {
        let result = build(dir, args);
        assert!(!result.status.success(), "{args:?}");
        assert!(!dir.join("test.rs").exists());
    }
    for code in [
        "export function bad(x){if(x>0)return 1;}",
        "export function bad(x){const n=1;n=x;return n;}",
        "export function bad(x){return eval(x);}",
        "export const bad = () => ({n:1});",
    ] {
        fs::write(dir.join("lib.js"), code).unwrap();
        let result = build(dir, &["lib.js", "--output", "test.rs"]);
        assert!(!result.status.success(), "{code}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("JSRN1200"));
        assert!(!dir.join("test.rs").exists());
    }
}
