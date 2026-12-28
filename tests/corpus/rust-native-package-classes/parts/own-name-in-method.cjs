function run(tag) { var P = class _P { static E = tag; m() { return [1].map(() => _P.E); } }; return new P().m(); }
console.log(run("a")[0], run("b")[0]);
