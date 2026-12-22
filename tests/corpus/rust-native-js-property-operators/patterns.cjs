// @rust-only
// @no-engine
const a = /ab/;
const b = /ab/;
a.note = "one";
console.log(a.note, b.note, Object.hasOwn(a, "note"));
console.log(delete a.note, a.note);
function make(global) {
  return new RegExp("a", global ? "g" : undefined);
}
console.log(make(true).flags, make(false).flags);
console.log("a".concat("-", 3, true));
function transform(pattern) {
  return "abc".replace(pattern, function(match) { return match.toUpperCase(); });
}
console.log(transform("a"), transform(/b/));
console.log("abc".search(/b/), "abc".search("z"));

const original = /abc/gi;
original.lastIndex = 2;
const copy = new RegExp(original);
console.log(copy.flags, copy.lastIndex, original.lastIndex, copy.test("ABC"));
console.log(new RegExp(/a/i, "").test("A"), RegExp(original) === original);

console.log("  left ".trimLeft(), " right  ".trimRight());
function checkKey(obj, key) { return key in Object(obj); }
console.log(checkKey({ "a,b": 1 }, ["a", "b"]), checkKey({}, ["absent"]));
const attrs = { configurable: true, enumerable: true };
const target = {};
Object.defineProperty(target, "x", { ...attrs, value: 7 });
console.log(target.x, Object.keys(target).join(","));
function define(target, key, value, enumerable = true) {
  Object.defineProperty(target, key, { configurable: true, writable: true, enumerable, value });
}
define(target, "hidden", 42, false);
console.log(target.hidden, Object.keys(target).join(","));

function install(obj, key, desc) { Object.defineProperty(obj, key, desc); }
install(target, "computed", { get() { return this.x + 1; }, configurable: true });
console.log(target.computed);
/** @param {string|RegExp|undefined} sep */
function splitParts(sep, limit) { return "a,b,c".split(sep, limit); }
console.log(splitParts(",", 2).join("-"), splitParts(/(,)/, 3).join("-"));
console.log(splitParts(undefined, undefined).join("-"), splitParts(",", 0).length);

function fallback() { console.log("default"); return { x: 9 }; }
function unpack(value) {
  const { inner: { x } = fallback() } = value;
  console.log(x);
}
unpack({});
unpack({ get inner() { console.log("get"); return { x: 3 }; } });
try { unpack({ inner: null }); } catch (error) { console.log(error instanceof TypeError); }

function serialize(obj, { EOL = "\n", finalEOL = true, replacer = null, spaces } = {}) {
  return JSON.stringify(obj, replacer, spaces).replace(/\n/g, EOL) + (finalEOL ? EOL : "");
}
console.log(JSON.stringify(serialize({ a: 1, b: [2] })));
console.log(JSON.stringify(serialize({ a: 1 }, { spaces: 2, EOL: "\r\n" })));
console.log(JSON.stringify(serialize({ a: 1, b: 2 }, { replacer: ["b"], finalEOL: false })));
console.log(JSON.stringify(serialize({ a: 1 }, { replacer: (key, value) => (key === "a" ? 9 : value) })));
