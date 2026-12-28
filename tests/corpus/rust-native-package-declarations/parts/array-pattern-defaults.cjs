const [a = 1, [b = 2, c] = [undefined, 3], ...rest] = [undefined, undefined, 7, 8];
console.log(a, b, c, JSON.stringify(rest));
let [x, y = x + 1] = [1];
y = [y];
console.log(x, JSON.stringify(y));
function f() { return a + b + x; }
console.log(f());
