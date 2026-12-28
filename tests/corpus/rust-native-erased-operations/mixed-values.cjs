// Values and tables that mix lists, functions, objects and text.
const table = [3, "ns", ["a", ["b", 1]], (x) => x + 1, { k: [1, "z", [2]] }];
console.log(table, table.length, table[2][1][0], table[3](4), table[4].k[2][0]);
for (const row of [[1, "a"], ["b", [2, 3]], [() => 7, { q: 1 }]]) {
  const [first, second] = row;
  console.log(typeof first, Array.isArray(second) ? second.length : typeof second === "object" ? second.q : second);
}
function pick(x) { return x ? { a: 1, b: "s" } : [1, 2]; }
const p = pick(true), q = pick(false);
console.log(p.a, p.b, q[0], q.length, Array.isArray(p), Array.isArray(q));
let v = { n: 1 }; const f = () => 2; let w = Math.random() < 2 ? f : v;
if (typeof w === "function") console.log(w()); else console.log(w.n);
const m = [{ t: "x", f: 1 }, { t: "y", g: "two" }, "plain", 9];
for (const e of m) { if (typeof e === "object") console.log(e.t, e.t === "x" ? e.f : e.g); else console.log(e); }
console.log(m.map((e) => (typeof e === "string" ? e.toUpperCase() : e.t || e * 2)), JSON.stringify(m), m.indexOf("plain"), m.includes(9));
const sorted = [[2, "b"], [1, "a"]].sort((a, b) => a[0] - b[0]); console.log(sorted, Object.fromEntries(sorted), new Map(sorted));
const opts = { list: [1, "2", { three: 3 }], cb: [String, Number] }; opts.list.push([4]); console.log(opts, opts.cb[0](5), opts.list[2].three, opts.list.at(-1)[0]);
