"use strict";
const assert = require("assert");
const strict = require("assert/strict");
const { strictEqual, deepStrictEqual } = require("node:assert");
function attempt(run) {
  try { run(); console.log("passed"); } catch (error) { console.log(error.name, error.code, JSON.stringify(error.message)); }
}
attempt(() => assert.strictEqual(1, 1));
attempt(() => assert.strictEqual(1, 2));
attempt(() => assert.strictEqual(0, -0));
attempt(() => assert.strictEqual(NaN, NaN));
attempt(() => assert.strictEqual("a", "b"));
attempt(() => assert.strictEqual("a longer string", "a longer strong"));
attempt(() => strictEqual("x".repeat(50), "x".repeat(49) + "y"));
attempt(() => assert.strictEqual(1, "1", "types differ"));
attempt(() => assert.strictEqual(true, 1));
attempt(() => assert.notStrictEqual(1, 1));
attempt(() => assert.notStrictEqual("same text", "same text"));
attempt(() => assert.notStrictEqual(1, 1, "must differ"));
attempt(() => assert.notStrictEqual(1, 2));
attempt(() => assert.deepStrictEqual({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }));
attempt(() => deepStrictEqual([1, 2], [1, 2]));
attempt(() => assert.notDeepStrictEqual({ a: 1 }, { a: 2 }));
attempt(() => assert.strictEqual(1, 2, new RangeError("mine")));
attempt(() => assert.fail());
attempt(() => assert.fail("because"));
attempt(() => assert.fail(new TypeError("typed")));
attempt(() => assert.ifError(null));
attempt(() => assert.ifError(undefined));
attempt(() => assert.ifError(new Error("inner")));
attempt(() => assert.ifError(new RangeError()));
attempt(() => assert.ifError("text"));
attempt(() => strict.equal(1, "1"));
attempt(() => strict.notEqual(1, 1));
attempt(() => strict.deepEqual([1], [1]));
const shim = { assert: { notStrictEqual: assert.notStrictEqual, strictEqual: assert.strictEqual } };
attempt(() => shim.assert.strictEqual(typeof shim, "string"));
attempt(() => shim.assert.notStrictEqual(shim, undefined));
console.log(typeof assert.strictEqual, typeof strict.equal);
