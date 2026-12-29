const { a = 1, b: { c = "x" } = {}, ...rest } = { z: 3 };
console.log(a, c, JSON.stringify(rest));
let { d = [] } = {};
d = d.length;
console.log(d);
function f() { return a + c + d; }
console.log(f());
