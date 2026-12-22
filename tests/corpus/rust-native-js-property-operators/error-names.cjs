// An error's `name` is inherited from its prototype until something assigns it,
// including after the program has read the built-in prototypes as values.
'use strict';
class Named extends Error {
  constructor(message) { super(message); this.name = "Named"; }
}
class Plain extends TypeError {}
class Field extends Error { code = "E1"; }

const named = new Named("boom");
console.log(named.name, named.message, String(named), named instanceof Error);
console.log(Object.keys(named).join());
console.log(new Plain("p").name, String(new Plain("p")), Object.keys(new Plain("p")).length);

var errorProto = Error.prototype;
var typeProto = TypeError.prototype;
let rangeProto = RangeError.prototype;
console.log(errorProto.name, typeProto.name, rangeProto.name, rangeProto.message === "");
console.log(named.name, new Plain("q").name, new TypeError("t").name, new Error("u").name);

var field = new Field("f");
console.log(field.name, field.code, Object.keys(field).join());
var range = new RangeError("r");
range.name = "Custom";
console.log(range.name, String(range), Object.keys(range).join(), Object.prototype.hasOwnProperty.call(range, "name"));

function show(value) { console.log(value.name, value.message, "name" in value, "message" in value, "stack" in value, Object.keys(value).join()); }
show(named); show(range); show(new Error("w")); show(new TypeError());
