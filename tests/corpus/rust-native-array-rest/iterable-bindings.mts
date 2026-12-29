// @rust-only
// @no-engine
function fromString() { const [...rest] = 'abc'; console.log(rest); }
function fromAny(value: any) { const [...rest] = value; console.log(rest); }
function fromSet() { const [...rest] = new Set([1]); console.log(rest); }
function withDefault() { const [x = 1, ...rest] = [2]; console.log(x, rest); }
function nested() { const [[x], ...rest] = [[2]]; console.log(x, rest); }
fromString();
fromAny([1]);
fromSet();
const [...rest] = [1, 2];
console.log(rest);
withDefault();
nested();
