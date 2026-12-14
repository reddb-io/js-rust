import * as parse from "./parse.mjs";
import { target } from "./core.mjs";
const obj = { tag: "obj:", invoke: target };
console.log(obj.invoke("a"), parse.parse("b"), parse.parse2("c"));
