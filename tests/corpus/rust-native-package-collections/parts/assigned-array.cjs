function info() { return { comment: "c", errors: [1] }; }
const a = Object.assign([1, 2], { empty: true });
console.log(a.length, a.empty, a[1]);
const b = Object.assign([1, 2], [5]);
console.log(b.join(), b.length);
const c = Object.assign([], ["x", "y"]);
console.log(c.length, c.join());
const d = Object.assign([], { empty: true }, info());
console.log(d.length, d.empty, d.comment);
