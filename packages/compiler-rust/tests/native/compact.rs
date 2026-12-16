use super::{binary, compiler, oracle, success};
use std::{fs, process::Command};

fn check_js(source: &str) {
    check_js_with_dependency(source, "module.exports = {value: 17};");
}

fn check_js_with_dependency(source: &str, dependency: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("entry.cjs");
    fs::write(&input, source).unwrap();
    fs::write(tmp.path().join("dep.cjs"), dependency).unwrap();
    let target = binary(tmp.path(), "check");
    let build = Command::new(compiler())
        .arg("build")
        .arg(&input)
        .args(["--no-engine", "--compact", "--out"])
        .arg(&target)
        .output()
        .unwrap();
    success(&build);
    let original = Command::new(oracle()).arg(&input).output().unwrap();
    success(&original);
    let result = Command::new(&target).output().unwrap();
    success(&result);
    assert_eq!(result.stdout, original.stdout);
    assert_eq!(result.stderr, original.stderr);
}

#[test]
fn destructured_unique_symbol_preserves_export_identity() {
    check_js_with_dependency(
        r#"
        const {key} = require('./dep.cjs');
        class Item {
            [key] = 7;
        }
        const value = new Item();
        console.log(value[key], key === require('./dep.cjs').key);
    "#,
        "module.exports = { key: Symbol('cell') };",
    );
}

#[test]
fn supported_commonjs_boundaries_match_node() {
    check_js(
        r#"
        while (false) require('./dep.cjs');
        try { console.log(require('./dep.cjs').value); } catch (error) { console.log('failed'); }
        false && require('./dep.cjs');
        var selected = true ? require('./dep.cjs') : require('./dep.cjs');
        if (false) { var path = require('path'); } console.log(path);
        function load() { return require('./dep.cjs'); }
        console.log(selected.value, load().value);
        exports.__proto__ = {};
    "#,
    );
}

#[test]
fn esm_commonjs_interop_and_unbound_require_match_node() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(temp.path().join("tsconfig.json"), r#"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","target":"ES2022","allowJs":true,"checkJs":false,"types":[],"lib":["ES2022","DOM"]}}"#).unwrap();
    fs::write(temp.path().join("dep.cjs"), "exports.value = 1;").unwrap();
    let input = temp.path().join("entry.js");
    fs::write(
        &input,
        r#"
        import * as namespace from './dep.cjs';
        export { value } from './dep.cjs';
        console.log(namespace.value);
        try { const dependency = require('./dep.cjs'); console.log(dependency.value); }
        catch (err) { console.log(err.name); }
    "#,
    )
    .unwrap();
    let target = binary(temp.path(), "interop");
    let build = Command::new(compiler())
        .arg("build")
        .arg(&input)
        .args(["--compact", "--no-engine", "--out"])
        .arg(&target)
        .output()
        .unwrap();
    success(&build);
    let expected = Command::new(oracle()).arg(&input).output().unwrap();
    let actual = Command::new(&target).output().unwrap();
    success(&expected);
    success(&actual);
    assert_eq!(expected.stdout, actual.stdout);
    assert_eq!(expected.stderr, actual.stderr);
}

#[test]
fn javascript_alias_omitted_argument_and_nullable_result() {
    check_js(
        r#"
        /** @param {string} text @param {string} delimiter */
        const split = (text, delimiter) => delimiter === undefined ? text : text.split(delimiter)[0];
        const api = {split};
        function choose(ok) { return ok ? api.split : null; }
        console.log(api.split("left:right"), api.split("left:right", ":"), choose(false) === null);
        const list = ["a","z"];
        list.splice.apply(list, [1,0,"b"]);
        console.log(list.join(""));
    "#,
    );
}

#[test]
fn javascript_named_array_property_and_flat_depth() {
    check_js(
        r#"
        var ranges = [];
        ranges.type = 'bytes';
        ranges.push({start: 0, end: 2});
        console.log(ranges.type, ranges.length, ranges[0].end);
        const nested = [[1], [2, 3]];
        console.log(nested.flat(Infinity).join(','));
    "#,
    );
}

#[test]
fn javascript_for_of_keeps_hoisted_var() {
    check_js(
        r#"
        function last() {
            const values = ["alpha", "beta"];
            for (var entry of values) console.log(entry);
            console.log(entry);
        }
        last();
    "#,
    );
}

#[test]
fn javascript_extracted_regex_exec_and_null_reads() {
    check_js(
        r#"
        const exec = RegExp.prototype.exec;
        const re = /a(b)?/g;
        const first = exec.call(re, ' aa');
        console.log(first[0], first[1], first.index, first.input, re.lastIndex);
        try { null.error; } catch (error) { console.log(error.name); }
    "#,
    );
}

#[test]
fn javascript_captured_namespaces() {
    check_js(
        r#"
        const math = Math;
        const json = JSON;
        const floor = math.floor;
        console.log(floor(-1.2), math.max(0, 5, 2), math === Math);
        console.log(json.stringify([json.parse("4"), math.round(-3.5)]));
    "#,
    );
}

#[test]
fn javascript_hmac_verifies_only_the_original() {
    check_js(
        r#"
        async function run() {
            const bytes = new TextEncoder();
            const key = await crypto.subtle.importKey('raw', bytes.encode('test key'),
                {name: 'HMAC', hash: 'SHA-256'}, false, ['sign', 'verify']);
            const message = bytes.encode('hello');
            const signature = await crypto.subtle.sign('HMAC', key, message);
            console.log(await crypto.subtle.verify('HMAC', key, signature, message));
            console.log(await crypto.subtle.verify('HMAC', key, signature, bytes.encode('hello!')));
        }
        run();
    "#,
    );
}

#[test]
fn javascript_hoisted_object_names_and_local_exports() {
    check_js(
        r#"
        function wrap(n) {
            var exports = {max: n, count: 5};
            console.log(typeof max);
            var {max, count: size} = exports;
            return max + size;
        }
        console.log(wrap(7), typeof exports);
    "#,
    );
}

#[test]
fn javascript_symbol_value_and_computed_require() {
    check_js(
        r#"
        var original = typeof Symbol !== "undefined" && Symbol;
        console.log(typeof original, typeof original("tag"), original("x") === original("x"));
        var dep = require("./dep.cjs");
        function load(name) { return require(name); }
        console.log(load("./dep.cjs").value, dep.value);
    "#,
    );
}

#[test]
fn javascript_http_methods_binding() {
    check_js(
        r#"
        var { METHODS } = require('node:http');
        console.log(METHODS.length, METHODS[0], METHODS[METHODS.length - 1]);
    "#,
    );
}

#[test]
fn javascript_object_spread_and_prototypes() {
    check_js(
        r#"
        const common = { x: 3, name: "value" };
        const dict = { __proto__: null, ...common, x: 4 };
        const obj = Object;
        const reflect = Reflect;
        console.log(dict.name, dict.x, obj.getPrototypeOf(dict) === null);
        console.log(reflect.getPrototypeOf([]) === Array.prototype);
        console.log(/** @type {{ __proto__?: typeof Array.prototype }} */ ([]).__proto__ === Array.prototype);
    "#,
    );
}

#[test]
fn javascript_inspection_and_string_method_references() {
    check_js(
        r#"
        const util = require('node:util');
        const normalize = String.prototype.normalize;
        console.log(normalize.call('e\u0301'), normalize.call('é', 'NFD').length);
        console.log(util.inspect({z: 3, a: 1}, {sorted: true, colors: false}));
    "#,
    );
}

#[test]
fn javascript_computed_optional_binding_can_change_type() {
    check_js(
        r#"
        function parse(key) {
            let value = process.env[key];
            if (value === undefined) value = false;
            return value;
        }
        console.log(parse("SCRIPT_C_MISSING_TEST_245"));
    "#,
    );
}

#[test]
fn javascript_apply_accepts_typed_array_views() {
    check_js(
        r#"
        const bytes = new Uint8Array([65, 66, 67, 68]);
        console.log(String.fromCharCode.apply(null, bytes.subarray(1, 3)));
    "#,
    );
}

#[test]
fn javascript_strict_callee_read_throws_at_use() {
    check_js(
        r#"
        'use strict';
        function f() {
            try { arguments.callee; }
            catch (err) { console.log(err.name); }
        }
        f();
    "#,
    );
}

#[test]
fn javascript_standard_descriptor_tty() {
    check_js(include_str!(
        "../../../../tests/corpus/rust-native-tty/main.cjs"
    ));
}

#[test]
fn compact_keeps_catch_and_finally() {
    check_js(
        r#"
        function read(value) {
            try { if (value) throw new Error("failed"); return 42; }
            catch (err) { console.log(err.message); return 0; }
            finally { console.log("finished"); }
        }
        console.log(read(false), read(true));
    "#,
    );
}

#[test]
fn compression_failure_preserves_published_files() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("main.js");
    fs::write(&input, "console.log(42);").unwrap();
    let target = binary(tmp.path(), "preserve");
    let paths = [
        target.clone(),
        target.with_extension("rs"),
        target.with_extension("ir.json"),
    ];
    for p in &paths {
        fs::write(p, "keep").unwrap();
    }
    let failure = Command::new(compiler())
        .arg("build")
        .arg(&input)
        .args(["--compact", "--pack", "--out"])
        .arg(&target)
        .env("JS_RUST_UPX", tmp.path().join("missing-packer"))
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(
        String::from_utf8_lossy(&failure.stderr).contains("--pack requires UPX"),
        "{}",
        String::from_utf8_lossy(&failure.stderr)
    );
    for p in &paths {
        assert_eq!(fs::read(p).unwrap(), b"keep");
    }
}
