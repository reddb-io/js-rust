import { types } from "./index.mjs";
const obj = { tag: "obj:", fn: function (item) { return this.tag + item; } };
console.log(obj.fn("0"), types.string("a"), types.enum("b"), types.record("c"));
