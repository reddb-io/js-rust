// Array callbacks held in untyped values: bundlers wrap every function in a
// helper that sets its name and returns it.
var __defProp = Object.defineProperty;
var __name = (target, value) => __defProp(target, "name", { value, configurable: true });
const list = [3, 1, 2, 1];
const words = ["a b", "c", "d e f"];
let removed = false;
const keep = /* @__PURE__ */ __name((entry) => {
  if (entry === 1) {
    removed = true;
    return false;
  }
  return true;
}, "keep");
let kept = [];
kept = list.filter(keep);
console.log(kept.join(), removed, keep.name);
const double = __name((value, index, all) => value * 2 + index + all.length, "double");
console.log(list.map(double).join());
const split = __name((text) => text.split(" "), "split");
console.log(words.flatMap(split).join("|"), words.map(split).length);
const size = __name(function (text) { return this === undefined ? "strict" : typeof this; }, "size");
console.log(words.map(size).length);
const walk = __name((value) => (Array.isArray(value) ? value.filter((item) => item != null).map(walk) : typeof value === "object" ? "object" : value), "walk");
console.log(JSON.stringify(walk([1, [2, null, [3]], {}, "x"])));
const sparse = [1, , 3];
let calls = 0;
const counted = __name((value) => { calls++; return value; }, "counted");
console.log(sparse.map(counted).length, calls, Object.keys(sparse.map(counted)).join(), sparse.filter(counted).length);
const holder = { get: (key) => ({ upper: (text) => text.toUpperCase(), missing: undefined, text: "no" })[key] };
console.log(words.map(holder.get("upper")).join());
for (const method of ["map", "filter", "flatMap"]) {
  for (const key of ["missing", "text"]) {
    try {
      const callback = holder.get(key);
      if (method === "map") console.log([].map(callback).length);
      else if (method === "filter") console.log(words.filter(callback).length);
      else console.log([].flatMap(callback).length);
    } catch (error) {
      console.log(method, key, error instanceof TypeError);
    }
  }
}
