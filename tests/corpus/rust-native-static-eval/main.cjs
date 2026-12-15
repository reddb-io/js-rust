// @rust-only
// @no-engine
"use strict";
function calculate(x) {
  const bias = 3;
  return eval("x * " + "(bias + 1)");
}
console.log(calculate(7), calculate(15));
console.log(eval("2 + 3 * 4"), eval("1 << 6"), eval("2 ** 5"));
console.log(eval("'a' + 'b'"), eval("true"), eval("5 % 3"));
console.log(eval("'answer ' + 42"));
const part = "2 * ";
const formula = part + "(4 + 6)";
console.log(eval(formula), eval("-5 + 3"), eval("!true"), eval("null"));
