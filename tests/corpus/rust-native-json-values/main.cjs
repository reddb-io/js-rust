"use strict";
// JSON text of class instances and built-in objects.
class Plain { constructor(a) { this.a = a; this.list = [a]; this.fn = () => 1; this.un = undefined; } get hidden() { return 1; } }
class Child extends Plain { constructor(a) { super(a); this["1"] = "first"; this.extra = { deep: new Plain(0) }; } }
class Custom { constructor(v) { this.v = v; } toJSON(key) { return { key, v: this.v }; } }
class Private { #p = 1; shown = this.#p; }
class Fail extends Error { constructor(m) { super(m); this.code = "E"; } }
function show(value) { return JSON.stringify(value); }
const any = (v) => v;
for (const value of [new Plain(1), new Child("x"), new Custom(3), new Private(), new Fail("m"), new Error("e"), [new Plain(2)], { inner: new Custom(4) }, new Map([[1, 2]]), new Set([1]), new Date(0), /x/g, new Uint8Array([1, 2]), Buffer.from("ab"), new URL("http://a.b/c"), Object.create({ up: 1 }), new Number(3), new String("s"), new Boolean(false), Promise.resolve(1), new WeakMap(), new URLSearchParams("a=1"), new Headers({ a: "1" }), new ArrayBuffer(2), Symbol("s"), function f() {}, Math, JSON, globalThis.Reflect]) {
  console.log(show(any(value)));
}
console.log(JSON.stringify(new Child("y"), null, 2));
console.log(JSON.stringify(new Child("y"), ["a", "extra", "deep"]));
console.log(JSON.stringify(any(new Child("y")), (key, value) => (key === "list" ? undefined : value)));
const cyc = new Plain(1); cyc.self = cyc;
try { show(cyc); } catch (error) { console.log(error.name, error.message); }
const gone = new Plain(5); delete gone.a; gone.later = 1;
console.log(show(gone));
