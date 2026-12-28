// @rust-only
// @no-engine
// An own "__proto__" data property (the prototype-pollution guard) holds values.
function writeKey(obj) {
  Object.defineProperty(obj, "__proto__", { value: undefined, writable: true, enumerable: true, configurable: true });
}
function collect(names) {
  const byName = {};
  for (const name of names) {
    if (name === "__proto__") writeKey(byName);
    byName[name] = [name, byName[name]];
  }
  return byName;
}
const result = collect(["a", "__proto__", "b"]);
console.log(Object.keys(result).join(), JSON.stringify(result));
console.log(result.__proto__[0], result["__proto__"][1] === undefined);
console.log(Object.getPrototypeOf(result) === Object.prototype, Object.hasOwn(result, "__proto__"));
for (const key in result) console.log("key", key);
