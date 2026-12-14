import * as util from "./util.mjs";
const obj = { tag: "ok", invoke: util.target };
console.log(obj.invoke());
let visits = 0;
function mark() { visits++; return new Error("x"); }
util.capture(mark(), mark);
console.log(visits);
