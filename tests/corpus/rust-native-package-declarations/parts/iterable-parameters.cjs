function* gen() { yield 1; yield 2; yield 3; }
const custom = { [Symbol.iterator]() { let n = 0; return { next: () => ({ value: n++, done: n > 3 }), return() { console.log("closed"); return {}; } }; } };
function first([a, b]) { return `${a}-${b}`; }
const arrow = ([a, ...rest]) => a + ":" + rest.join();
function defaults([a = 5, b = 6] = [7]) { return a + b; }
console.log(first([1, 2]), first("xy"), first(new Set([3, 4])), first(new Map([[1, 2]])), first(gen()), first(custom));
console.log(arrow([1, 2, 3]), arrow("abc"), arrow(new Set([3, 4])), arrow(gen()));
console.log(defaults(), defaults([]), defaults([1]), defaults(gen()));
console.log(Object.entries({ a: 1, b: 2 }).map(([k, v]) => k + v).join(), [...new Map([["x", 1]])].map(([k, v]) => k + v).join());
class Box { constructor([w, h]) { this.w = w; this.h = h; } area([scale]) { return this.w * this.h * scale; } }
console.log(new Box([2, 3]).area([10]), new Box(new Set([4, 5])).area(gen()));
const g = gen();
const [p, q] = g;
console.log(p, q, [...g].length);
const [r, ...s] = custom;
console.log(r, s.join());
for (const [k, v] of [new Set(["m", "n"]), "op"]) console.log(k, v);
for (const value of [undefined, null, 5, {}]) {
  try { first(value); } catch (error) { console.log(error.name, error.message); }
  try { arrow(value); } catch (error) { console.log(error.name, error.message); }
}
