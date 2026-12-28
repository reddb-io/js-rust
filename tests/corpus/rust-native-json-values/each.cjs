"use strict";
// JSON text of one value of every kind.
class Plain { constructor(a) { this.a = a; } }
class Fail extends Error { constructor(m) { super(m); this.code = "E"; } }
function t(name, make) { try { console.log(name, JSON.stringify(make())); } catch (error) { console.log(name, error.name, error.message); } }
t("plain", () => new Plain(1));
t("fail", () => new Fail("m"));
t("error", () => new Error("e"));
t("map", () => new Map([[1, 2]]));
t("set", () => new Set([1]));
t("date", () => new Date(0));
t("regex", () => /x/g);
t("bytes", () => new Uint8Array([1, 2]));
t("u16", () => new Uint16Array([1, 2]));
t("buffer", () => Buffer.from("ab"));
t("url", () => new URL("http://a.b/c"));
t("create", () => Object.create({ up: 1 }));
t("number", () => new Number(3));
t("string", () => new String("s"));
t("boolean", () => new Boolean(false));
t("promise", () => Promise.resolve(1));
t("weakmap", () => new WeakMap());
t("params", () => new URLSearchParams("a=1"));
t("headers", () => new Headers({ a: "1" }));
t("arraybuffer", () => new ArrayBuffer(2));
t("symbol", () => Symbol("s"));
t("function", () => function f() {});
t("class", () => Plain);
t("math", () => Math);
t("json", () => JSON);
t("reflect", () => globalThis.Reflect);
t("iterator", () => [1][Symbol.iterator]());
t("generator", () => (function* () {})());
t("proxy", () => new Proxy({ p: 1 }, {}));
t("bigint", () => 1n);
t("nested", () => ({ m: new Map(), u: new URL("http://a.b"), n: null, i: Infinity, e: new Fail("z") }));
t("controller", () => new AbortController());
t("space", () => JSON.stringify({ a: 1 }, null, new Number(1)));
