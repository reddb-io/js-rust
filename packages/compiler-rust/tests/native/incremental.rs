use super::{compiler, success};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn emit(root: &Path, input: &str, extra: &[&str]) -> Output {
    let out = root.join("out/program.rs");
    Command::new(compiler())
        .arg("build")
        .arg(root.join(input))
        .args(["--no-engine", "--emit", "rust", "--out"])
        .arg(out)
        .args(extra)
        .env("JS_RUST_NATIVE_CARGO_TARGET_DIR", root.join("artifacts"))
        .env("JS_RUST_TRACE_PHASES", "1")
        .env("JS_RUST_TRANSLATION_CACHE", "1")
        .output()
        .unwrap()
}

fn expect(result: Output, status: &str) {
    success(&result);
    let text = String::from_utf8(result.stderr).unwrap();
    assert!(text.contains(status), "{status}: {text}");
    if status.starts_with("analysis=hit") {
        assert!(
            !text.contains("frontend started") && !text.contains("Rust emission started"),
            "{text}"
        );
    }
}

#[test]
fn one_module_edit_preserves_independent_bodies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = root.join("main.ts");
    let exe = super::binary(root, "many");
    let write_module = |index: usize, add: usize| {
        fs::write(
            root.join(format!("dep{index}.ts")),
            format!("export function f{index}(arg: number): number {{ return arg + {add}; }}\n"),
        )
        .unwrap();
    };
    let mut source = String::new();
    let mut calls = Vec::new();
    for i in 0..40 {
        write_module(i, i + 10);
        source.push_str(&format!("import {{f{i}}} from './dep{i}';\n"));
        calls.push(format!("f{i}(2)"));
    }
    fs::write(
        &entry,
        format!("{source}console.log({});\n", calls.join(" + ")),
    )
    .unwrap();
    let build = |enabled: bool, expected: &str| {
        let output = Command::new(compiler())
            .arg("build")
            .arg(&entry)
            .args([
                "--no-engine",
                "--chunk-bytes",
                "160",
                "--crate-bytes",
                "2300000",
                "--out",
            ])
            .arg(&exe)
            .env("JS_RUST_TRACE_PHASES", "1")
            .env("JS_RUST_TRANSLATION_CACHE", if enabled { "1" } else { "0" })
            .output()
            .unwrap();
        success(&output);
        let actual = Command::new(&exe)
            .env("PATH", "")
            .env("JS_RUST_RUST_HEAP_AUDIT", "1")
            .output()
            .unwrap();
        success(&actual);
        assert_eq!(String::from_utf8(actual.stdout).unwrap().trim(), expected);
        assert!(actual.stderr.is_empty());
        String::from_utf8(output.stderr).unwrap()
    };
    build(true, "1260");
    write_module(15, 99);
    let trace = build(true, "1334");
    assert!(
        trace.contains("semantic modules checked=2 reused=39"),
        "{trace}"
    );
    assert!(
        trace.contains("function bodies reused=40 emitted=1"),
        "{trace}"
    );
    let rust = fs::read(exe.with_extension("rs")).unwrap();
    let ir = fs::read(exe.with_extension("ir.json")).unwrap();
    build(false, "1334");
    assert_eq!(rust, fs::read(exe.with_extension("rs")).unwrap());
    assert_eq!(ir, fs::read(exe.with_extension("ir.json")).unwrap());
    assert!(build(true, "1334").contains("analysis=hit rust=hit"));
}

#[test]
fn semantic_cache_checks_type_only_imports_and_transitive_dependents() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("value.ts"), "export type Value = number;").unwrap();
    fs::write(
        dir.join("bridge.ts"),
        "export type { Value } from './value';",
    )
    .unwrap();
    fs::write(dir.join("other.ts"), "export const item = 42;").unwrap();
    fs::write(dir.join("main.ts"), "import type { Value } from './bridge'; import {item} from './other'; const v:Value = item; console.log(v);").unwrap();
    let compile = || emit(dir, "main.ts", &[]);
    success(&compile());
    let last_good = fs::read(dir.join("out/program.rs")).unwrap();
    fs::write(dir.join("value.ts"), "export type Value = string;").unwrap();
    for _ in 0..2 {
        let result = compile();
        let trace = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{trace}");
        assert!(
            trace.contains("semantic modules checked=3 reused=1"),
            "{trace}"
        );
        assert!(
            trace.contains("TS2322") && trace.contains("main.ts"),
            "{trace}"
        );
        assert_eq!(last_good, fs::read(dir.join("out/program.rs")).unwrap());
    }
    fs::write(dir.join("value.ts"), "export type Value = number;").unwrap();
    expect(compile(), "analysis=hit rust=hit");
    fs::write(dir.join("other.ts"), "export const item = 'invalid';").unwrap();
    let result = compile();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("TS2322"));
}

#[test]
fn translation_cache_reuses_bodies_only_on_a_matching_abi() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = root.join("main.ts");
    let output = root.join("out/program.rs");
    let source = |n, extra: &str| {
        format!(
            "function first(x: number) {{ return x + {n}; }}
            function second(x: number) {{ return x * 3; }}
            console.log(first(4), second(6));{extra}"
        )
    };
    let build = || emit(root, "main.ts", &[]);
    let compare = || {
        let full = root.join("out/clean.rs");
        success(
            &Command::new(compiler())
                .arg("build")
                .arg(&entry)
                .args(["--no-engine", "--emit", "rust", "--out"])
                .arg(&full)
                .env("JS_RUST_TRANSLATION_CACHE", "0")
                .output()
                .unwrap(),
        );
        assert_eq!(fs::read(&output).unwrap(), fs::read(full).unwrap());
    };
    fs::write(&entry, source(1, "")).unwrap();
    expect(build(), "analysis=miss rust=miss");
    let original = fs::read_to_string(&output).unwrap();
    fs::write(&entry, source(2, "")).unwrap();
    let result = build();
    success(&result);
    let log = String::from_utf8(result.stderr).unwrap();
    let counts = log
        .lines()
        .find_map(|s| s.split_once("function bodies reused="))
        .unwrap()
        .1;
    let (reused, emitted) = counts.split_once(" emitted=").unwrap();
    assert!(
        reused.parse::<usize>().unwrap() > 0 && emitted.parse::<usize>().unwrap() > 0,
        "{log}"
    );
    let updated = fs::read_to_string(&output).unwrap();
    assert_ne!(original, updated);
    // Reusing a sibling body must still refresh Function.prototype.toString.
    assert!(original.contains("function first(x: number) { return x + 1; }"));
    assert!(updated.contains("function first(x: number) { return x + 2; }"));
    assert!(!updated.contains("function first(x: number) { return x + 1; }"));
    compare();
    expect(build(), "analysis=hit rust=hit");
    fs::write(
        &entry,
        source(
            3,
            "function added(x: string) { return x + '!'; } console.log(added('hi'));",
        ),
    )
    .unwrap();
    expect(build(), "function bodies reused=0 ");
    compare();
    // A partial read must never publish any bytes from a damaged sidecar.
    let cache = fs::read_dir(root.join("artifacts/translation-v1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(cache.join("program.rs"), "truncated").unwrap();
    fs::write(
        &entry,
        source(
            4,
            "function added(x: string) { return x + '!'; } console.log(added('hi'));",
        ),
    )
    .unwrap();
    expect(build(), "function bodies reused=0 ");
    compare();
}

#[test]
fn translation_cache_rebuilds_a_damaged_binary_sidecar() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let input = root.join("main.cjs");
    fs::write(&input, "console.log(6 * 7);").unwrap();
    let exe = root.join("out/app.exe");
    let cache = root.join("artifacts");
    let build = || {
        Command::new(compiler())
            .arg("__stage-crates")
            .arg(&input)
            .args(["--no-engine", "--crate-bytes", "2300000", "--out"])
            .arg(&exe)
            .env("JS_RUST_NATIVE_CARGO_TARGET_DIR", &cache)
            .env("JS_RUST_TRACE_PHASES", "1")
            .env("JS_RUST_TRANSLATION_CACHE", "1")
            .output()
            .unwrap()
    };
    expect(build(), "analysis=miss rust=miss");
    let expected = fs::read(exe.with_extension("ir.json")).unwrap();
    let entry = fs::read_dir(cache.join("translation-v1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("module.ir.json");
    fs::write(entry, "incomplete").unwrap();
    expect(build(), "analysis=miss rust=hit");
    assert_eq!(fs::read(exe.with_extension("ir.json")).unwrap(), expected);
    expect(build(), "analysis=hit rust=hit");
    let result = Command::new(compiler())
        .arg("__stage-crates")
        .arg(&input)
        .args([
            "--no-engine",
            "--crate-bytes",
            "2300000",
            "--chunk-bytes",
            "1",
            "--out",
        ])
        .arg(&exe)
        .env("JS_RUST_NATIVE_CARGO_TARGET_DIR", &cache)
        .env("JS_RUST_TRACE_PHASES", "1")
        .env("JS_RUST_TRANSLATION_CACHE", "1")
        .output()
        .unwrap();
    expect(result, "analysis=miss rust=miss");
}

#[test]
fn translation_cache_handles_output_inside_directory_globs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"types":[],"lib":["es2022"]},"include":["*.ts"]}"#,
    )
    .unwrap();
    fs::write(root.join("main.ts"), "const n: number = 42;").unwrap();
    let out = root.join("program.rs");
    // Preserve the real output name across the first and second directory scans.
    fs::write(&out, "existing").unwrap();
    let build = || {
        Command::new(compiler())
            .arg("build")
            .arg(root.join("main.ts"))
            .args(["--emit", "rust", "--out"])
            .arg(&out)
            .env("JS_RUST_NATIVE_CARGO_TARGET_DIR", root.join("artifacts"))
            .env("JS_RUST_TRACE_PHASES", "1")
            .env("JS_RUST_TRANSLATION_CACHE", "1")
            .output()
            .unwrap()
    };
    expect(build(), "analysis=miss rust=miss");
    expect(build(), "analysis=hit rust=hit");
    fs::write(root.join("new.d.ts"), "declare const bad: BadType;").unwrap();
    assert!(!build().status.success());
}

#[test]
fn translation_cache_follows_package_entry_points_and_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let package = root.join("node_modules/example");
    fs::create_dir_all(&package).unwrap();
    fs::write(root.join("main.cjs"), "console.log(require('example'));").unwrap();
    fs::write(
        package.join("one.cjs"),
        "module.exports = require('./data.json').n;",
    )
    .unwrap();
    fs::write(package.join("two.cjs"), "module.exports = 100;").unwrap();
    let data = package.join("data.json");
    let manifest = package.join("package.json");
    fs::write(&data, r#"{"n":11}"#).unwrap();
    fs::write(&manifest, r#"{"name":"example","main":"one.cjs"}"#).unwrap();
    let build = || emit(root, "main.cjs", &[]);
    let out = root.join("out/program.rs");
    expect(build(), "analysis=miss rust=miss");
    expect(build(), "analysis=hit rust=hit");
    let first = fs::read(&out).unwrap();
    fs::write(&data, r#"{"n":12}"#).unwrap();
    expect(build(), "analysis=miss rust=miss");
    let second = fs::read(&out).unwrap();
    assert_ne!(first, second);
    fs::write(&manifest, r#"{"name":"example","main":"two.cjs"}"#).unwrap();
    expect(build(), "analysis=miss rust=miss");
    assert_ne!(second, fs::read(&out).unwrap());
    expect(build(), "analysis=hit rust=hit");
}

#[test]
fn translation_cache_preserves_diagnostics_and_bypass() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = root.join("main.ts");
    fs::write(&entry, "const n: number = 2; console.log(n);").unwrap();
    let build = |variable: &str, value: &str| {
        Command::new(compiler())
            .arg("build")
            .arg(&entry)
            .args(["--emit", "rust", "--out"])
            .arg(root.join("out/main.rs"))
            .env("JS_RUST_NATIVE_CARGO_TARGET_DIR", root.join("cache"))
            .env("JS_RUST_TRACE_PHASES", "1")
            .env(variable, value)
            .output()
            .unwrap()
    };
    expect(
        build("JS_RUST_TRANSLATION_CACHE", "1"),
        "analysis=miss rust=miss",
    );
    expect(
        build("JS_RUST_TRANSLATION_CACHE", "1"),
        "analysis=hit rust=hit",
    );
    expect(
        build("JS_RUST_TRANSLATION_CACHE", "0"),
        "translation cache disabled",
    );
    let trace = root.join("trace.json");
    expect(
        build("JS_RUST_TRACE_FRONTEND_IR", trace.to_str().unwrap()),
        "translation cache disabled",
    );
    assert!(trace.is_file());
    expect(
        build("JS_RUST_LAZY_COMMONJS_SOURCE_LIMIT", "512"),
        "analysis=miss",
    );
    fs::write(
        &entry,
        "const n: number = 2; console.log(n); let x: number; console.log(x);",
    )
    .unwrap();
    assert!(!build("JS_RUST_TRANSLATION_CACHE", "1").status.success());
}

#[test]
fn translation_cache_tracks_js_and_recovers_from_corruption() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = "main.cjs";
    fs::write(
        root.join(entry),
        "const x = require('./dep.cjs'); console.log(x);",
    )
    .unwrap();
    let dep = root.join("dep.cjs");
    fs::write(&dep, "module.exports = 21;").unwrap();
    let out = root.join("out/program.rs");
    let build = || emit(root, entry, &[]);
    expect(build(), "analysis=miss rust=miss");
    let old = fs::read(&out).unwrap();
    fs::remove_file(&out).unwrap();
    expect(build(), "analysis=hit rust=hit");
    assert_eq!(old, fs::read(&out).unwrap());
    let time = fs::metadata(&dep).unwrap().modified().unwrap();
    fs::write(&dep, "module.exports = 22;").unwrap();
    fs::File::options()
        .write(true)
        .open(&dep)
        .unwrap()
        .set_modified(time)
        .unwrap();
    expect(build(), "analysis=miss rust=miss");
    let new = fs::read(&out).unwrap();
    assert_ne!(old, new);
    let cache = fs::read_dir(root.join("artifacts/translation-v1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!cache.join("module.ir.json").exists());
    for name in ["program.rs", "manifest.json"] {
        fs::write(cache.join(name), "broken").unwrap();
        expect(build(), "analysis=miss");
        assert_eq!(new, fs::read(&out).unwrap());
        expect(build(), "analysis=hit rust=hit");
    }
    expect(
        emit(root, entry, &["--env-default", "MODE=test"]),
        "analysis=miss rust=miss",
    );
    expect(build(), "analysis=hit rust=hit");
    fs::write(&dep, "module.exports = ;").unwrap();
    assert!(!build().status.success());
    assert_eq!(new, fs::read(out).unwrap());
}

#[test]
fn translation_cache_tracks_types_configuration_and_lookup_misses() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"extends":"./base.json","include":["src/**/*"]}"#,
    )
    .unwrap();
    let base = root.join("base.json");
    fs::write(&base,r#"{"compilerOptions":{"target":"ES2022","module":"esnext","moduleResolution":"bundler","strict":true,"lib":["es2022"],"types":[]}}"#).unwrap();
    let entry = "src/main.ts";
    let ambient = src.join("types.d.ts");
    let decl = |t: &str| {
        format!(
            "interface Console {{ log(n: number): void; }} declare var console: Console; type NumberAlias = {t};"
        )
    };
    fs::write(&ambient, decl("number")).unwrap();
    fs::create_dir(src.join("dep")).unwrap();
    fs::write(src.join("dep/index.ts"), "export const n = 41;").unwrap();
    fs::write(
        root.join(entry),
        "import { n } from './dep'; const observed: NumberAlias = n; console.log(observed);",
    )
    .unwrap();
    let build = || emit(root, entry, &[]);
    expect(build(), "analysis=miss rust=miss");
    expect(build(), "analysis=hit rust=hit");
    fs::write(&ambient, decl("number | never")).unwrap();
    expect(build(), "analysis=miss rust=hit");
    let output = root.join("out/program.rs");
    let prior = fs::read(&output).unwrap();
    fs::write(src.join("dep.ts"), "export const n = 42;").unwrap();
    expect(build(), "analysis=miss rust=miss");
    assert_ne!(prior, fs::read(&output).unwrap());
    fs::remove_file(src.join("dep.ts")).unwrap();
    expect(build(), "analysis=miss rust=miss");
    assert_eq!(prior, fs::read(&output).unwrap());
    let extra = src.join("extra.d.ts");
    fs::write(&extra, "declare const invalid: DoesNotExist;").unwrap();
    assert!(!build().status.success());
    fs::remove_file(extra).unwrap();
    expect(build(), "analysis=hit rust=hit");
    fs::write(&ambient, decl("string")).unwrap();
    assert!(!build().status.success());
    fs::write(&ambient, decl("number | never")).unwrap();
    fs::write(&base, "{").unwrap();
    assert!(!build().status.success());
    assert_eq!(prior, fs::read(output).unwrap());
}
