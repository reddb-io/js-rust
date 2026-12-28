// Loops left through try, break and continue.
function retry(f) { let n = 0; while (true) { try { return f(n); } catch (e) { if (e.code === "A" && n < 3) { n++; continue; } throw e; } } }
console.log(retry((n) => { if (n < 2) { const e = new Error("x"); e.code = "A"; throw e; } return n; }));
try { retry(() => { throw new Error("no"); }); } catch (e) { console.log(e.message); }
function scan(list) { outer: for (const x of list) { for (;;) { try { if (x > 2) break outer; if (x === 1) continue outer; break; } finally { console.log("f", x); } } console.log("after", x); } return "done"; }
console.log(scan([0, 1, 2, 3, 4]));
function* g() { try { yield 1; yield 2; } finally { console.log("closed"); } }
function first() { for (const v of g()) { try { return v; } catch { break; } } }
console.log(first());
for (;;) { try { break; } catch {} }
let k = 0; do { try { k++; if (k === 2) continue; } finally { console.log("k", k); } } while (k < 4);
