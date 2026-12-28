function run(tag) { var P = class _P { static E = tag; static get f() { return _P.E; } static get g() { return () => _P.E; } }; return P; }
console.log(run("a").f, run("b").g());
