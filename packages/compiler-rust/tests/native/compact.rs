use super::{binary, compiler, oracle, success};
use std::{fs, process::Command};

pub(super) fn check_js(source: &str) {
    check_js_with_dependency(source, "module.exports = {value: 17};");
}

fn check_js_with_dependency(source: &str, dependency: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("entry.cjs");
    fs::write(&input, source).unwrap();
    fs::write(tmp.path().join("dep.cjs"), dependency).unwrap();
    compile_and_compare(&input, tmp.path());
}

fn compile_and_compare(input: &std::path::Path, root: &std::path::Path) {
    let target = binary(root, "check");
    let build = Command::new(compiler())
        .arg("build")
        .arg(input)
        .args(["--no-engine", "--compact", "--out"])
        .arg(&target)
        .output()
        .unwrap();
    success(&build);
    let original = Command::new(oracle()).arg(input).output().unwrap();
    success(&original);
    let result = Command::new(&target).output().unwrap();
    success(&result);
    assert_eq!(result.stdout, original.stdout);
    assert_eq!(result.stderr, original.stderr);
}

#[test]
fn javascript_dynamic_arguments_keep_rest_and_receiver() {
    check_js(
        r#"
        function invoke(obj, name) {
            return obj[name](2, 4, 8);
        }
        function shorter(obj, name) {
            return obj[name](10);
        }
        const target = {
            base: 3,
            sum(a, b, ...tail) {
                console.log(this.base, a, b, tail.length, tail[0]);
                return this.base + a;
            }
        };
        console.log(invoke(target, 'sum'), shorter(target, 'sum'));
        "#,
    );
}

#[test]
fn javascript_literal_data_preserves_order_and_module_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let fields = (0..96)
        .map(|i| format!(r#""k{i}":{{"name":"é😀","items":[null,true,false,-0,{i}]}}"#))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        root.join("data.json"),
        format!(r#"{{{fields},"k0":{{"name":"first"}}}}"#),
    )
    .unwrap();
    let input = root.join("entry.cjs");
    fs::write(
        &input,
        r#"
        const data = require('./data.json');
        const again = require('./data.json');
        const keys = Object.keys(data);
        console.log(keys.length, keys[0], keys[95], data.k0.name);
        console.log(data.k1.name, data.k1.items[0], data.k1.items[1], data.k1.items[2]);
        console.log(1 / data.k1.items[3], data.k1.items[4], data.k95.items[4]);
        data.k1.name = 'changed';
        console.log(again === data, again.k1.name, data.k2.name, data.k1.items === data.k2.items);
    "#,
    )
    .unwrap();
    compile_and_compare(&input, root);
    let generated = fs::read_to_string(root.join("check.rs")).unwrap();
    assert!(generated.contains("native_literal_data(&["));
}

#[test]
fn javascript_dynamic_reads_and_calls_keep_receiver_and_mutation() {
    check_js(
        r#"
        function read(value, key) { return value[key]; }
        function invoke(value) { return value.next(2); }
        const first = { n: 1, next(x) { return this.n + x; } };
        const second = { next(x) { return this.n * x; }, n: 6 };
        console.log(invoke(first), invoke(second), read(first, 'n'), read(second, 'n'));
        first.next = second.next;
        first.n = 5;
        console.log(invoke(first), read(first, 'n'));
        const withGetter = { n: 2, get total() { return this.n + 1; } };
        console.log(read(withGetter, 'total'), read([1, 2, 3], 'length'), read('A😀', 'length'));
        "#,
    );
}

#[test]
fn javascript_lazy_function_prototype_identity_and_descriptor() {
    check_js(
        r#"
        function make(id) {
            return function Thing() { return id; };
        }
        const a = make(1), b = make(2);
        const desc = Object.getOwnPropertyDescriptor(a, 'prototype');
        console.log(desc.value === a.prototype, desc.enumerable, desc.configurable, desc.writable);
        console.log(a.prototype === a.prototype, a.prototype === b.prototype);
        console.log(a.prototype.constructor === a, a(), b());
        const replacement = { tag: 5 };
        b.prototype = replacement;
        console.log(b.prototype === replacement, a.prototype === replacement);
        "#,
    );
}

#[test]
fn javascript_stream_constructor_alias() {
    check_js(
        r#"
        var Stream = require('stream').Stream;
        var util = require('util');
        function Body() {}
        util.inherits(Body, Stream);
        const body = new Body();
        body.on('data', value => console.log(value));
        console.log(body.emit('data', 42));
        console.log(Stream === require('node:stream'));
    "#,
    );
}

#[test]
fn javascript_legacy_stream_listener_isolation() {
    check_js(
        r#"
        var Stream = require('stream');
        var util = require('util');
        function Source() {
            Stream.call(this);
        }
        util.inherits(Source, Stream);
        const first = new Source();
        const second = new Source();
        first.on('data', function (s) { console.log(s); });
        console.log(first.emit('data', 'hello'), second.emit('data', 'other'));
    "#,
    );
}

#[test]
fn javascript_default_import_stream_heritage() {
    check_js(
        r#"
        const streams = require('node:stream');
        function wrap(value) {
            return value && typeof value === 'object' && 'default' in value ? value : { 'default': value };
        }
        const wrapped = wrap(streams);
        class Filter extends wrapped['default'].Transform {
            constructor() { super(); }
        }
        const filter = new Filter();
        console.log(filter instanceof Filter, typeof filter.on);
    "#,
    );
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
fn javascript_form_data_arguments() {
    check_js(
        r#"
        function side() { console.log('evaluated'); return 1; }
        const value = new FormData(undefined, side());
        console.log(value.has('empty'));
        try { new FormData({}, side()); }
        catch (error) { console.log(error.name, error.message); }
    "#,
    );
}

#[test]
fn javascript_bind_null_prefix() {
    check_js(
        r#"
        function demo() {
            function callback(error, result) { console.log(error, result); }
            const done = callback.bind(this, null);
            done(42);
        }
        demo();
    "#,
    );
}

#[test]
fn javascript_object_alias_and_concat() {
    check_js(
        r#"
        var Alias = Object;
        var proto = Alias.getPrototypeOf;
        console.log(proto({}) === Object.prototype);
        /** @param {string} items */
        function add(items) {
            if (!items) return '';
            return items.concat('x');
        }
        console.log(add('a'), add(['a']).length, add(['long']).length);
        console.log(add({ tag: 'own', concat(value) { return this.tag + value; } }));
    "#,
    );
}

#[test]
fn javascript_function_prototype_apply_bind() {
    check_js(
        r#"
        const bind = Function.prototype.bind;
        const apply = Function.prototype.apply;
        const add = (a, b) => a + b;
        const plusOne = bind.call(add, null, 1);
        console.log(apply.call(plusOne, null, [2]));
        const reflectApply = Reflect.apply;
        console.log(reflectApply(add, null, [4, 5]));
        const out = process.stdout, err = process.stderr;
        console.log(out.fd, err.fd);
    "#,
    );
}

#[test]
fn javascript_guarded_string_arguments() {
    check_js(
        r#"
        /** @param {string} value */
        function save(value) {
            if (value) console.log(value);
            else console.log('missing');
        }
        /** @param {string} value */
        function run(value) {
            save(value);
            console.log(typeof value === 'string' ? value : '');
        }
        const api = { run };
        api.run(undefined);
        api.run('ok');
        const get = Object.getPrototypeOf;
        console.log(get({}) === Object.prototype);
    "#,
    );
}

#[test]
fn javascript_env_may_be_absent() {
    check_js(
        r#"
        /** @returns {string} */
        function read() { return process.env.SCRIPTC_FIXTURE_ABSENCE; }
        delete process.env.SCRIPTC_FIXTURE_ABSENCE;
        console.log(read());
        process.env.SCRIPTC_FIXTURE_ABSENCE = 'ok';
        console.log(read());
    "#,
    );
}

#[test]
fn javascript_extracted_function_source() {
    check_js(
        r#"
        const source = Function.prototype.toString;
        console.log(typeof source, source.call(Array), source.call(Symbol));
    "#,
    );
}

#[test]
fn javascript_jsdoc_regex_argument() {
    check_js(
        r#"
        /** @param {string} pattern */
        const check = (pattern, text) => pattern.test(text);
        const helpers = { check };
        console.log(helpers.check(/b/, 'abc'));
    "#,
    );
}

#[test]
fn javascript_array_guarded_parameter() {
    check_js(
        r#"
        const util = { isArray: Array.isArray };
        class List {
            visit(item) {
                if (util.isArray(item)) item.forEach(x => console.log(x));
                else console.log(item);
            }
        }
        new List().visit('text');
        new List().visit(['a', 'b']);
    "#,
    );
}

#[test]
fn javascript_optional_slice() {
    check_js(
        r#"
        function part(input) { return input?.slice(0, 2); }
        console.log(part('abcd'), part([1, 2, 3]).length, part(undefined));
    "#,
    );
}

#[test]
fn javascript_promise_own_method() {
    check_js(
        r#"
        const task = Promise.resolve(1);
        const alias = task;
        task.then = function (callback) {
            console.log('custom');
            return Promise.resolve(callback(7));
        };
        alias.then(x => x + 1).then(value => console.log(value));
        console.log(alias.then === task.then);
        console.log(Object.getOwnPropertyNames(alias).join(','));
    "#,
    );
}

#[test]
fn javascript_function_declaration_key() {
    check_js(
        r#"
        function key(x) { return x; }
        const dict = { 'function key(x) { return x; }': 9, other: 2 };
        console.log(dict[key]);
        key.toString = () => 'other';
        console.log(dict[key]);
    "#,
    );
}

#[test]
fn javascript_instance_assignment_expression() {
    check_js(
        r#"
        const slot = Symbol('items');
        class Bag {
            constructor() {
                const value = (this[slot] = { count: 2 });
                console.log(value === this[slot]);
            }
        }
        const bag = new Bag();
        console.log(bag[slot].count);
    "#,
    );
}

#[test]
fn javascript_error_extra_fields() {
    check_js(
        r#"
        const err = new Error('bad');
        err.status = err.statusCode = 400;
        err.message += ' request';
        console.log(err.message, err.status, err.statusCode);
        console.log(Object.getOwnPropertyNames(err).join(','));
    "#,
    );
}

#[test]
fn javascript_readable_queue_limits() {
    check_js(
        r#"
        new ReadableStream({
            start(controller) {
                console.log(controller.desiredSize);
                controller.enqueue(new Uint8Array([1, 2, 3]));
                console.log(controller.desiredSize);
            },
            pull(controller) {
                controller.enqueue(new Uint8Array([4]));
                console.log(controller.desiredSize);
                controller.close();
            }
        }, { highWaterMark: 2 });
        new ReadableStream({
            pull(controller) { console.log('unexpected'); controller.close(); }
        }, { highWaterMark: 0 });
    "#,
    );
}

#[test]
fn javascript_let_self_capture() {
    check_js(
        r#"
        function save(callback) { return callback; }
        function check(enabled) {
            let callback = enabled && save(() => { callback = null; });
            if (callback) callback();
            console.log(callback);
        }
        check(true);
        check(false);
    "#,
    );
}

#[test]
fn javascript_mixed_string_and_array() {
    check_js(
        r#"
        function processChunk(text, chunk) {
            var result = text ? '' : [];
            function append() {
                if (text) result += chunk;
                else result.push(chunk);
            }
            append();
            console.log(result.length, text ? result + '!' : 'array');
        }
        processChunk(true, 'hello');
        processChunk(false, 'hello');
    "#,
    );
}

#[test]
fn javascript_hash_explicit_utf8() {
    check_js(
        r#"
        const crypto = require('crypto');
        console.log(crypto.createHash('sha1').update('maçã', 'utf8').digest('base64'));
    "#,
    );
}

#[test]
fn javascript_url_optional_base() {
    check_js(
        r#"
        function resolve(path, useBase) {
            return new URL(path, useBase ? 'https://example.org/x/' : undefined).href;
        }
        console.log(resolve('https://example.org/a', false), resolve('../b', true));
        console.log(new URL('https://example.org', undefined).pathname);
    "#,
    );
}

#[test]
fn javascript_process_custom_event() {
    check_js(
        r#"
        function count(obj) { return obj.listenerCount('sample'); }
        process.once('sample', value => console.log(value));
        console.log(count(process), process.emit('sample', 7));
        console.log(process.listenerCount('sample'), process.emit('sample', 8));
        process.stdout.write('Olá\n', 'utf-8');
    "#,
    );
}

#[test]
fn javascript_optional_number_add() {
    check_js(
        r#"
        function total(items) {
            var sum = 0;
            for (let i = 0; i < items.length; i++) sum += items[i] + 2;
            return sum;
        }
        console.log(total([1, 2, 3]));
    "#,
    );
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
