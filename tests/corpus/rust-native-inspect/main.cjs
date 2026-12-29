"use strict";
// `util.inspect` of cycles, errors, collections, classes and options.
const util = require("util");
const { inspect, format } = util;
Error.stackTraceLimit = 0;
// cycles
const loop = { name: "loop" };
loop.self = loop;
loop.list = [loop, { inner: loop }];
console.log(loop);
const a = {}, b = { a };
a.b = b;
console.log([a, b]);
const ring = new Map();
ring.set("me", ring);
console.log(ring);
// accessors, symbols, hidden properties
const props = { get only() { return 1; }, set only2(v) {}, get both() { return { deep: 1 }; }, set both(v) {}, [Symbol("sym")]: "s", [Symbol.for("x y")]: 1 };
Object.defineProperty(props, "hidden", { value: 5, enumerable: false });
console.log(props);
console.log(inspect(props, { getters: true }));
console.log(inspect(props, { getters: "get" }));
console.log(inspect(props, { showHidden: true }));
console.log(inspect([1, 2], true), inspect({ a: { b: { c: {} } } }, false, 0), inspect("s", false, null, true));
// options
const deep = { one: { two: { three: { four: { five: 1 } } } }, arr: [[[[[1]]]]] };
console.log(inspect(deep, { depth: 0 }));
console.log(inspect(deep, { depth: 1 }));
console.log(inspect(deep, { depth: null }));
console.log(inspect(deep, { depth: Infinity, compact: false }));
console.log(inspect(deep, { depth: 5, compact: 1 }));
console.log(inspect(deep, { depth: 5, compact: true }));
console.log(inspect({ b: 1, a: 2, c: [3, 1] }, { sorted: true }));
console.log(inspect([1, 2, 3, 4, 5], { maxArrayLength: 2 }), inspect(new Set([1, 2, 3]), { maxArrayLength: 1 }), inspect("abcdefgh", { maxStringLength: 3 }));
console.log(inspect({ a: 1234567.891, b: 1000n, c: -98765 }, { numericSeparator: true }));
console.log(inspect({ a: 1, b: "x", c: null, d: undefined, e: true, f: Symbol("q"), g: /r/, h: new Date(0), i: () => {}, j: [1n] }, { colors: true }));
console.log(inspect({ a: "x".repeat(20), b: "y".repeat(20) }, { breakLength: 40 }));
console.log(inspect({ a: "x".repeat(60), b: "y".repeat(60) }, { breakLength: Infinity }));
// custom
class Money {
  constructor(n) { this.n = n; }
  [inspect.custom](depth, options, inspectFn) {
    return `Money<${depth}, ${inspectFn(this.n, options)}, ${options.stylize("st", "number")}, ${typeof options.breakLength}>`;
  }
}
console.log(new Money(5), { m: new Money([1, 2]) }, [[new Money({ a: 1 })]]);
console.log(inspect(new Money("x"), { colors: true }), inspect(new Money(1), { customInspect: false }));
const wrapped = { [inspect.custom]() { return { replaced: [1, 2, 3] }; } };
console.log(wrapped, { wrapped });
const multi = { [Symbol.for("nodejs.util.inspect.custom")]() { return "line1\nline2"; } };
console.log({ a: { multi } });
// tags
class Tagged { get [Symbol.toStringTag]() { return "Tag"; } }
console.log(new Tagged(), { [Symbol.toStringTag]: "own" }, Object.create({ [Symbol.toStringTag]: "proto" }));
// errors
const error = new Error("plain");
console.log(error, [error], { error });
class CustomError extends Error { constructor(m) { super(m); this.code = "E_CODE"; } }
console.log(new CustomError("custom"));
class Named extends Error { constructor(m) { super(m); this.name = "Renamed"; } }
console.log(new Named("renamed"));
console.log(new TypeError("with cause", { cause: new RangeError("inner") }));
console.log(new AggregateError([new Error("one"), new TypeError("two")], "many"));
const extra = new Error("extra");
extra.info = { a: 1 };
extra.cause = "assigned";
console.log(extra, Object.keys(extra), Object.keys(new Error("x", { cause: 1 })));
console.log(new Error(""), new Error("multi\nline"), { e: new Error("multi\nline") });
