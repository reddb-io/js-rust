class Conn { constructor(id) { this.id = id; } name() { return "c" + this.id; } }
const describe = (conn, tag) => tag + (conn ? conn.name() : "closed");
let conn = new Conn(1);
function close() { conn = null; }
console.log(describe(conn, "a:"));
close();
console.log(describe(conn, "b:"), { conn }.conn === null, conn == null, !conn);
class Pool {
  constructor() { this.active = new Conn(2); this.size = 1; this.names = ["x"]; }
  drop() { this.active = undefined; this.size = null; this.names = null; }
  report() { const { active, size, names } = this; return [describe(active, "p:"), size, names ? names.length : "no names"]; }
}
const pool = new Pool();
console.log(JSON.stringify(pool.report())); pool.drop(); console.log(JSON.stringify(pool.report()));
function count(items) {
  let total = 0, best = null, first = "", rest = [];
  for (const item of items) { total += item; if (best === null || item > best) best = item; first = first || String(item); rest.push(item); }
  if (total > 5) { first = null; rest = undefined; }
  return { total, best, first, rest };
}
console.log(JSON.stringify(count([1, 2])), JSON.stringify(count([4, 5])));
function withDefault(limit = 10, label = "l") { if (limit > 5) limit = undefined; if (label === "l") label = null; return [limit, label]; }
console.log(JSON.stringify([withDefault(), withDefault(3, "m")]));
let lookup = "start";
lookup = new Map([["a", "b"]]).get("missing");
console.log(lookup, [lookup].length, typeof lookup);
