function run(tag) { var P = class _P { static E = tag; m() { const make = () => { const inner = (n) => n > 0 ? new _P() : null; return inner(1); }; return make(); } }; const p = new P().m(); return [p instanceof P, p.constructor === P, P.E]; }
console.log(run("a").join(), run("b").join());
