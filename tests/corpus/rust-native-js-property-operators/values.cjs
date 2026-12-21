// @rust-only
// @no-engine
const copy = Object.assign;
const target = {};
console.log(copy(target, { a: 1 }, null, { a: 3 }).a, copy(target) === target);
function identifiers() {
  var item = "start";
  console.log(item);
  var item = [Symbol("key")];
  console.log(item.length);
}
identifiers();
var seen = new WeakMap();
const key = {};
seen.set(key, "stored");
console.log(seen.get(key));
const opts = { list: [] };
opts.list.push.apply(opts.list, ["a", "b"]);
console.log(opts.list.join(","));
const state = {};
state.count = 6;
console.log(state.count++, state.count);
const get = () => 42;
Object.defineProperty(state, "answer", { get });
console.log(state.answer);
console.log(Number.prototype === Object.getPrototypeOf(1));
console.log(String.prototype === Object.getPrototypeOf("s"));
console.log(Array.prototype === Object.getPrototypeOf([]));
console.log(Symbol.prototype === Symbol.prototype);
