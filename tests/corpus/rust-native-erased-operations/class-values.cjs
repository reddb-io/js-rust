"use strict";
// Classes constructed through values, with every kind of parameter list.
class A0 { constructor(a, b = 2) { this.a = a; this.b = b; } sum() { return this.a + this.b; } }
class A1 extends A0 { constructor(...rest) { super(rest[0], rest.length); this.rest = rest; } }
class A2 { constructor({ x, y = 5 } = {}) { this.x = x; this.y = y; } }
class A3 { get kind() { return "three"; } }
class A4 extends Error { constructor(message, code) { super(message); this.name = "A4"; this.code = code; } }
class A5 { constructor() { this.count = arguments.length; } }
class A6 { constructor(f) { this.value = f ? f(6) : "none"; } }
class A7 { static create(...args) { return new this(...args); } constructor(n) { this.n = n; } }
class A8 extends A7 {}
class A9 { constructor() { return { replaced: true }; } }
class B0 { constructor(v) { this.v = v; } }
class B1 { constructor(v) { this.v = [v]; } }
class B2 { constructor(v) { this.v = { v }; } }
class B3 { constructor(v) { this.v = String(v); } }
class B4 { constructor(v) { this.v = v === undefined; } }
class B5 { constructor(v) { this.v = typeof v; } }
class B6 extends Uint8Array {}
class B7 extends Map {}
class B8 { constructor(v) { if (v) throw new RangeError("no " + v); } }
class B9 { #secret; constructor(v) { this.#secret = v; } reveal() { return this.#secret; } }

const registry = { A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, B0, B1, B2, B3, B4, B5, B9 };
function make(name, ...args) {
  const Constructor = registry[name];
  return new Constructor(...args);
}
function one(Constructor, value) { return new Constructor(value); }
function none(Constructor) { return new Constructor(); }
function two(Constructor, a, b) { return new Constructor(a, b); }

for (const name of Object.keys(registry)) {
  const Constructor = registry[name];
  const show = (value) => {
    const text = value instanceof Error ? `${value.name}|${value.message}|${value.code}` : JSON.stringify(value);
    console.log(name, value.constructor.name, value instanceof Constructor, text);
  };
  show(none(Constructor));
  if (name !== "A2" && name !== "A6") {
    show(one(Constructor, 1));
    show(two(Constructor, 1, 7));
    show(make(name, 3, 4, 5));
  }
}
console.log(one(A2, { x: 9 }).x, one(A2, { x: 9, y: 1 }).y);
console.log(one(A6, (v) => v * 7).value, one(A0, 1).sum(), one(B9, "hidden").reveal());
console.log(A7.create(4).n, A8.create(5).constructor.name);
for (const bad of [undefined, null, 5, "text", {}, () => 1]) {
  try { console.log(one(bad, 1)); } catch (error) { console.log(error.name, error.message); }
}
try { one(B8, "way"); } catch (error) { console.log(error instanceof RangeError, error.message); }
const holder = { v: 1, w: 2 };
const instance = one(B0, holder);
delete instance.v;
console.log("v" in instance, Object.keys(instance), delete instance.missing);
const bytes = one(B6, [1, 2, 3, 4]);
console.log(bytes.length, bytes.subarray(1, 3) instanceof B6, bytes.subarray(1, 3)[0]);
console.log(one(B7, [["a", 1]]).get("a"), none(B7).size);
console.log(one(Set, [1, 1, 2]).size, two(Date, 2020, 5).getFullYear(), one(Array, 3).length);
