function f() {
const seen = [];
for (const value of new Set([1, 2])) seen.push(value);
seen.push("a" + 1);
console.log(JSON.stringify(seen));
}
f();
