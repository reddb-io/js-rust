function run(tag) { var P = class _P { static E = tag; get f() { return () => _P.E; } }; return new P().f(); }
console.log(run("a"), run("b"));
