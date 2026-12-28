let x = [1, 2];
console.log(x.length);
x = 5;
console.log(x);
let [p, q] = (() => ["a", "b"])();
q = 7;
console.log(p, q);
