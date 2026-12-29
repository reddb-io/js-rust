// `__proto__: value` in an object literal chooses the prototype. It is never an
// own property, and a value that is neither an object nor null is ignored.
var base = { kind: "base", greet: function () { return "hi " + this.name; } };
var child = { __proto__: base, name: "child" };
console.log(child.greet(), child.kind, Object.keys(child).join(), Object.getPrototypeOf(child) === base);

var bare = { __proto__: null, a: 1 };
console.log(Object.getPrototypeOf(bare) === null, Object.keys(bare).join());

function pick(value) { return { __proto__: value, own: true }; }
console.log(Object.getPrototypeOf(pick(null)) === null, Object.getPrototypeOf(pick(base)) === base);
console.log(Object.getPrototypeOf(pick(5)) === Object.prototype, Object.getPrototypeOf(pick(undefined)) === Object.prototype);
console.log(Object.keys(pick(base)).join(), pick(base).kind, pick(base).own);

var order = [];
function note(value) { order.push(typeof value); return value; }
var ordered = { first: note("a"), __proto__: note(base), last: note(3) };
console.log(order.join(), ordered.kind, Object.keys(ordered).join());

function clone(source) {
  if (source === null || typeof source !== "object") return source;
  if (source instanceof Object) var copy = { __proto__: Object.getPrototypeOf(source) };
  else var copy = Object.create(null);
  Object.getOwnPropertyNames(source).forEach(function (key) {
    Object.defineProperty(copy, key, Object.getOwnPropertyDescriptor(source, key));
  });
  return copy;
}
var copied = clone(child);
console.log(copied !== child, copied.name, copied.greet(), Object.getPrototypeOf(copied) === base);
