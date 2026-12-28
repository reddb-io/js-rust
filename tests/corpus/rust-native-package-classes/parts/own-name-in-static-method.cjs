function run(tag) { var P = class _P { static E = tag; static f() { return () => _P.E; } }; return P.f(); }
console.log(run("a")(), run("b")());
