function run(tag) { var P = class _P { static E = tag; async f() { const g = async () => _P.E; return await g(); } *h() { const k = () => _P.E; yield k(); } }; return new P(); }
run("a").f().then((value) => console.log(value)); console.log([...run("b").h()][0]);
