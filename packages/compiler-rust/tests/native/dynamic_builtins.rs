//! Each input runs once under Node and once as an isolated native executable.
use super::compact::check_js;

#[test]
fn methods_added_on_returned_subclasses() {
    check_js(
        r#"
class Base {}
class Special extends Base {
    label(n) { return 'item-' + n; }
}
class Maker {
    create() { return new Base(); }
    pick() { return this.create(); }
}
class Specific extends Maker {
    create() { return new Special(); }
    run() {
        const result = this.pick();
        console.log(result.label(7));
    }
}
new Specific().run();
class Named extends Base {
    get title() { return 'derived'; }
}
function inspect(value) {
    return value instanceof Base ? value.title : 'other';
}
console.log(inspect(new Base()), inspect(new Named()), inspect(null));
class First { constructor() { this.label = 'a'; } }
class Other { constructor() { this.label = 'b'; } }
class Stack {
    constructor() { this.items = [new First()]; }
    add(value) { this.items.push(value); }
    set top(value) {
        const items = this.items;
        items[items.length - 1] = value;
    }
    removeIf(ctor) {
        const item = this.top;
        if (item instanceof ctor) this.items.pop();
    }
    get top() {
        const items = this.items;
        return items[items.length - 1];
    }
}
const stack = new Stack();
console.log(stack.top.label);
stack.add(new Other());
console.log(stack.top.label);
stack.removeIf(Other);
console.log(stack.top.label);
function replace(owner, value) { owner.top = value; }
replace(stack, new Other());
console.log(stack.top.label, Object.hasOwn(stack, 'top'));
stack.add(new First());
console.log(stack.top.label);
"#,
    );
}

#[test]
fn dynamic_properties_and_iteration() {
    check_js(
        r#"
class Base {
    set current(v) { this.slot = v; }
    get current() { return this.slot; }
}
class Derived extends Base {}
function write(obj, v) { obj.current = v; }
function apply(fn, obj) { fn(obj, 8); }
const d = new Derived();
apply(write, d);
console.log(d.current, Object.hasOwn(d, 'current'));
function read({current}) { return current; }
/** @param {Object} obj */
function own(obj) { return Object.keys(obj).join(','); }
function invoke(fn, obj) { return fn.call(null, obj); }
console.log(invoke(read, d), invoke(own, d));
function assign(target, key, val) { target[key] = val; return target[key]; }
const data = {};
const key = Symbol('id');
console.log(assign(data, key, 42), assign(data, 5, 19), Object.keys(data).join(','));
let calls = 0;
function source(obj) { calls++; return obj; }
function count(obj) {
    let n = 0;
    for (const k in source(obj)) { if (k === 'skip') continue; n++; }
    return n;
}
console.log(count(undefined), count(null), count({a: 1, skip: 3}), calls);
try { own(null); } catch (e) { console.log(e.name); }
"#,
    );
}

#[test]
fn querystring_parser_as_a_value() {
    check_js(
        r#"
const qs = require('node:querystring');
const parse = qs.parse;
const q = parse('q=red+db&v=one&v=%2B&empty&__proto__=data');
console.log(q.q, q.v.join(','), q.empty === '', q.__proto__);
console.log(Object.getPrototypeOf(q) === null, Object.keys(q).join(','));
console.log(Object.keys(parse(undefined)).length, qs.parse('n=42').n);
"#,
    );
}

#[test]
fn callable_prototype_chain() {
    check_js(
        r#"
function Wrapper(value) {
    if (!(this instanceof Wrapper)) return new Wrapper(value);
    function result() { return result.value; }
    Object.setPrototypeOf(result, this);
    result.value = value;
    return result;
}
Wrapper.prototype = function () {};
Wrapper.prototype.read = function () { return this.value; };
const a = new Wrapper(7);
const b = Wrapper(8);
console.log(a instanceof Wrapper, b instanceof Wrapper);
console.log(a(), b.read());
console.log(Object.getPrototypeOf(Object.getPrototypeOf(a)) === Wrapper.prototype);
try { Object.setPrototypeOf(Wrapper.prototype, a); } catch (err) { console.log(err.name); }
Object.setPrototypeOf(a, null);
console.log(Object.getPrototypeOf(a) === null, a instanceof Wrapper, a.read, a());
console.log(b instanceof Wrapper, b.read());
"#,
    );
}

#[test]
fn copied_event_descriptors_use_call_receiver() {
    check_js(
        r#"
const EventEmitter = require('events').EventEmitter;
function copy(dst, src) {
    for (const key of Object.getOwnPropertyNames(src)) {
        if (key === 'on' || key === 'emit' || key === 'listenerCount') {
            Object.defineProperty(dst, key, Object.getOwnPropertyDescriptor(src, key));
        }
    }
}
function first() {}
function second() {}
copy(first, EventEmitter.prototype);
copy(second, EventEmitter.prototype);
first.on('answer', function (v) { console.log(v, this === first); });
console.log(second.emit('answer', 10), first.emit('answer', 42));
console.log(first.listenerCount('answer'), second.listenerCount('answer'));
"#,
    );
}

#[test]
fn javascript_factory_preserves_callable_result() {
    check_js(
        r#"
class Label {}
function decorate(fn) {
    return function wrapper(value) { return fn(value); };
}
/** @returns {Label} */
function create() {
    const result = decorate(function (value) { return value + 1; });
    result.parent = Label;
    result.make = function make() { return create(); };
    return result;
}
const instance = create();
instance.version = 'v1';
instance.alias = instance.version;
console.log(typeof instance, instance instanceof Label);
console.log(instance(4), instance.parent === Label, instance.alias);
console.log(instance.make()(8));
"#,
    );
}

#[test]
fn array_join_and_optional_fields() {
    check_js(
        r#"
/** @param {Array|String} input */
function join(input) {
    var items;
    if (typeof input === 'string') items = [input];
    else if (Array.isArray(input)) items = input.slice();
    else throw new TypeError('input');
    for (var i = 0; i < items.length; i++) console.log(items[i]);
    return items.length;
}
console.log(join([]), join('text'), join(['a', 'b']));
/** @param {string|undefined} name */
function key(name) { return name && name.toLowerCase() || 'fallback'; }
function pick(options) {
    const record = {name: undefined};
    return key(options.name || record.name);
}
console.log(pick({}), pick({name: 'UPPER'}));
function normalize(prefix, value = 'ok', enabled) {
    return enabled !== false ? prefix + value : value;
}
function apply(fn) { return fn('pre-'); }
console.log(normalize('', 'plain', false), apply(normalize));
/** @param {Object<string, any>} options */
function Options(options) { this.label = options && options.label || 'none'; }
function wrap(opts) {
    const arg = typeof opts === 'function' ? {label: 'callback'} : opts;
    return new Options(arg).label;
}
console.log(wrap(undefined), wrap({label: 'ok'}));
/** @param {string} flag */
function separator(flag) { return flag ? '.' : ''; }
function fromOptions(options) { return separator(options.dotted); }
console.log(fromOptions({dotted: false}) === '', fromOptions({dotted: true}));
/** @param {string} thing */
function isContainer(thing) { return Array.isArray(thing) || isRecord(thing); }
function isRecord(x) { return typeof x === 'object' && x !== null; }
function classify(x) { return isContainer(x); }
console.log(classify(7), classify([]), classify({}));
/** @param {string} input */
function encode(input) { return encodeURIComponent(input).replace(/%20/g, '+'); }
function invoke(fn, value) { return fn.call(null, value); }
console.log(invoke(encode, 42), invoke(encode, 'a b'), invoke(encode, false));
"#,
    );
}

#[test]
fn constructor_and_prototype_aliases() {
    check_js(
        r#"
const http = require('node:http');
const {constants} = require('node:zlib');
console.log(http.METHODS.includes('GET'), http.METHODS.includes('INVALID'));
console.log(typeof http.ServerResponse, typeof http.IncomingMessage);
console.log(http.ServerResponse.prototype === http.IncomingMessage.prototype);
console.log(constants.Z_SYNC_FLUSH);
class Box {}
function install(ctor, name, fn) { ctor.prototype[name] = fn; }
function invoke(obj, key) { return obj[key](7); }
install(Box, 'increment', function (n) { return n + 1; });
console.log(invoke(new Box(), 'increment'));
"#,
    );
}

#[test]
fn collection_iteration() {
    check_js(
        r#"
function iterator(value) { return value[Symbol.iterator](); }
function spread(value) { return [...value]; }
console.log(spread('a😀b').length, spread('a😀b')[1], spread([1, 2]).join('-'));
function append(target, values) { target.push(...values); }
const values = [1];
append(values, [2, 3]);
console.log(values.join(','));
function call(obj, args) { return obj.read(...args()); }
function run(obj) {
    return call(obj, function () {
        obj.read = function () { return -1; };
        return [5];
    });
}
console.log(run({base: 7, read: function (n) { return this.base + n; }}));
function scan(text) {
    const chars = [...text];
    let i = 0;
    while (/^[a-z]$/.test(chars[i])) i++;
    return /^undefined$/.test(chars[i]) && i;
}
console.log(scan('abc'));
/** @param {Array<string|number>} parts */
function visit(parts) {
    const ready = true;
    if (ready && !parts) return 'empty';
    return parts.join('/');
}
function forward(fn, arg) { return fn.call(null, arg); }
console.log(forward(visit, undefined), forward(visit, ['a', 2]));
const m = new Map();
m.set("a", 7);
const it = iterator(m);
console.log(it[Symbol.iterator]() === it);
console.log(it.next().value.join(":"));
m.set("b", 8);
console.log(it.next().value.join(":"));
console.log(it.next().done);
m.set("c", 9);
console.log(it.next().done);
const set = new Set();
set.add("x");
const si = iterator(set);
console.log(si.next().value, si.next().done);
const text = iterator("a😀b");
console.log(text.next().value, text.next().value, text.next().value, text.next().done);
const proto = Object.getPrototypeOf;
console.log(proto(it) === proto(iterator(m)), proto(it) === proto(si));
console.log(proto(proto(it)) === proto(proto(si)));
"#,
    );
}

#[test]
fn borrowed_builtins() {
    check_js(
        r#"
function read(owner, name) { return owner[name]; }
function has(owner, name) { return name in owner; }
const { isArray } = Array;
console.log(isArray([]), isArray({}));
const isView = read(ArrayBuffer, 'isView');
console.log(typeof isView, isView(new Uint8Array(3)), isView([]), isView(undefined));
console.log(has(String, 'prototype'), has(String.prototype, 'indexOf'));
const indexOf = read(String.prototype, 'indexOf');
console.log(indexOf.call('native', 't'));
const get = read(Map.prototype, 'get');
const set = read(Map.prototype, 'set');
const m = new Map();
console.log(set.call(m, 'key', 7) === m, get.call(m, 'key'));
const size = Object.getOwnPropertyDescriptor(Map.prototype, 'size');
console.log(typeof size.get, size.enumerable, size.get.call(m));
console.log(Object.prototype.hasOwnProperty.call(Map, 'prototype'));
console.log(Object.keys(Map.prototype).length);
"#,
    );
}

#[test]
fn constructors_and_symbols() {
    check_js(
        r#"
function create(Ctor) { return new Ctor('detail'); }
const e = create(TypeError);
console.log(e.name, e.message);
console.log(e instanceof TypeError, e instanceof Error);
const proto = Reflect.getPrototypeOf;
console.log(proto(e) === TypeError.prototype, proto(proto(e)) === Error.prototype);
const id = Symbol('private');
class Store {}
function put(ctor, key, value) { ctor[key] = value; }
function read(ctor, key) { return ctor[key]; }
put(Store, id, 42);
console.log(read(Store, id));
put(Store, id, 43);
console.log(read(Store, id));
console.log(Object.keys(Store).length);
"#,
    );
}

#[test]
fn structured_stack() {
    check_js(
        r#"
function collect() {
    const target = {};
    Error.captureStackTrace(target);
    return target;
}
function caller() { return collect(); }
const original = Error.prepareStackTrace;
const limit = Error.stackTraceLimit;
Error.stackTraceLimit = 2;
const target = caller();
Error.prepareStackTrace = function (obj, stack) { return stack; };
const stack = target.stack;
console.log(stack.length, stack[0].getFunctionName(), stack[1].getFunctionName());
console.log(stack[0].getFileName().endsWith('entry.cjs'));
console.log(stack[0].getLineNumber() > 0, stack[0].getColumnNumber() > 0);
console.log(stack[0].isEval(), stack[0].isNative());
console.log(Object.keys(target).length, target.stack === stack);
Error.prepareStackTrace = original;
Error.stackTraceLimit = limit;
"#,
    );
}

#[test]
fn date_mutation() {
    check_js(
        r#"
function apply(d, key, n) { return d[key](n); }
const d = new Date(2024, 1, 28);
const alias = d;
const copy = new Date(d);
console.log(apply(d, 'setDate', 29) === alias.getTime());
console.log(alias.getDate(), copy.getDate());
console.log(new Date(apply(d, 'setDate', 30)).getMonth());
console.log(new Date(apply(d, 'setDate', 0)).getDate());
console.log(apply(d, 'setTime', -1.8), d.getUTCMilliseconds());
console.log(new Date(apply(d, 'setUTCFullYear', 42)).getUTCFullYear());
console.log(Number.isNaN(apply(d, 'setTime', Infinity)));
console.log(Number.isNaN(apply(d, 'setUTCDate', 3)));
console.log(apply(d, 'setUTCFullYear', 1970));
"#,
    );
}
