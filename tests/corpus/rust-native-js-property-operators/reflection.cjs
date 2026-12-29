// Built-in type tags, constructors reached as values, and function source text.
function tags(context) {
  var DataView = context.DataView, Map = context.Map, Promise = context.Promise, Set = context.Set;
  var WeakMap = context.WeakMap, WeakSet = context.WeakSet, ArrayBuffer = context.ArrayBuffer;
  var Symbol = context.Symbol;
  var toStringTag = Symbol.toStringTag;
  var objectToString = context.Object.prototype.toString;
  var values = [new DataView(new ArrayBuffer(1)), new Map(), Promise.resolve(), new Set(), new WeakMap(), new WeakSet(), new ArrayBuffer(2), [], {}, function () {}];
  for (var i = 0; i < values.length; i++) {
    var value = values[i];
    console.log(objectToString.call(value), toStringTag in value, value[toStringTag], Symbol.iterator in value);
  }
}
tags(globalThis);

var failure = new Error("one");
var silent = new Error();
console.log(JSON.stringify([failure.message, silent.message, Object.keys(failure), Object.keys(silent)]));
console.log(String(failure), String(silent), failure.name);
silent.message = "later";
console.log(silent.message, String(silent));

function show(value) {
  console.log(JSON.stringify(value + ""));
}
function declared(a, b) { // keep this comment
  return a + b;
}
var arrow = (x) => x * 2;
var expression = function () { return 1; };
var named = function inner(y) { return y; };
var object = { method(z) { return z; }, async later() {}, prop: function () {} };
var sources = [declared, arrow, expression, named, object.method, object.later, object.prop];
for (var i = 0; i < sources.length; i++) show(sources[i]);
var functionToString = (function (context) { return context.Function.prototype.toString; })(globalThis);
console.log(functionToString.call(declared) === String(declared), `${arrow}`);

function members(context, value) {
  console.log(value.constructor === context.Function, value.hasOwnProperty === context.Object.prototype.hasOwnProperty);
  console.log(context.Object.prototype.hasOwnProperty.call(value, "constructor"), "constructor" in value);
}
members(globalThis, declared);
members(globalThis, arrow);

declared.toString = function () { return "custom"; };
show(sources[0]);

// Standard prototypes read as values are ordinary objects.
console.log(TypeError.prototype.name, RangeError.prototype.name, JSON.stringify(Error.prototype.message));
var typeProto = TypeError.prototype;
var baseProto = globalThis.Error.prototype;
const syntaxProto = global.SyntaxError.prototype;
console.log(typeof typeProto, typeof baseProto, syntaxProto.name, typeProto.constructor === TypeError);
console.log(Object.getPrototypeOf(typeProto) === baseProto, Object.getPrototypeOf(new TypeError("x")) === typeProto);
console.log(Object.create(RangeError.prototype) instanceof Error);
console.log(Number.prototype === Object.getPrototypeOf(1), String.prototype === Object.getPrototypeOf("s"), Symbol.prototype === Symbol.prototype);

// Feature detection reads Symbol statics as values (graceful-fs).
var queueKey = typeof Symbol === "function" && typeof Symbol.for === "function" ? Symbol.for("queue") : "queue";
console.log(typeof queueKey, typeof Symbol.keyFor, typeof Symbol.for, queueKey === Symbol.for("queue"));
var holder = {};
var shared = [1];
Object.defineProperty(holder, queueKey, { get: function () { return shared; } });
console.log(holder[queueKey].length, Object.getOwnPropertySymbols(holder).length);
