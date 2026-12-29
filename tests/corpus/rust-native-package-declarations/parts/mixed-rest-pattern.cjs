const [h, ...t] = [1, "a", true];
const pair = [h, t];
console.log(JSON.stringify(pair), t.length, t[0]);
function f(list) { const [x, ...rest] = [list, 2, 3]; return { x, rest }; }
console.log(JSON.stringify(f("q")));
let [p, ...q] = [1, 2, 3];
q.push(4);
q = q.concat([5]);
console.log(JSON.stringify([p, q]));
