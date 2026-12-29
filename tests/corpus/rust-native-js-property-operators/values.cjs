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

const sparse = [, "active", ,];
console.log(sparse.length, Object.keys(sparse).join(","), sparse[1]);

function unpack() {
    const values = new Set();
    values.add(3);
    values.add(2);
    values.add(3);
    values.add(5);
    const [first, ...rest] = values;
    console.log(first, rest.join(","));
}
unpack();

function boxed(value) { return new String(value).valueOf(); }
console.log(boxed("text"), boxed(42), boxed(null));

function tagged(key, value) {
    const read = () => value;
    read[key] = true;
    return read;
}
const answer = tagged("flag", 42);
console.log(answer(), answer.flag);

function decode(label) {
    return new TextDecoder(label).decode(new Uint8Array([65, 66]));
}
console.log(decode("utf-8"), decode("  ASCII "), decode(undefined));
function remove(target, key) { return delete target[key]; }
const symbolKey = Symbol("k");
const item = Object.create(null);
item.x = 1;
item[symbolKey] = 2;
console.log(remove(item, symbolKey), remove(item, "x"), Object.keys(item).length);
function delta(a, b) {
  var n = a - b;
  console.log(String(n--), String(++n), typeof n);
}
delta(5, 2);
delta(5n, 2n);
function defineAt(target, useIndex, desc) {
  Object.defineProperty(target, useIndex ? 7 : "text", desc);
}
const entries = Object.create(null);
defineAt(entries, true, { value: "seven" });
defineAt(entries, false, { value: "test" });
console.log(entries[7], entries.text);
function makeWords(value) {
  const words = [];
  words[0] = value;
  words[1] = -1;
  return new Uint32Array(words);
}
const words = makeWords(42);
console.log(words[0], words[1]);

var Mode;
(function (mode) {
  mode["first"] = "one";
  mode["second"] = "two";
})(Mode || (Mode = {}));
console.log(Object.keys(Mode).join(","), Object.values(Mode).join(","));
