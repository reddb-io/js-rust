class Base { hello(n) { return "base " + n; } shared() { return "s" + this.tag; } }
class Commands extends Base {
  constructor() { super(); this.tag = "T"; }
  run(name, ...args) { const fn = this[name]; if (typeof fn !== "function") return "no " + name; return fn.apply(this, args); }
  start(a, b) { return "start " + a + b + this.tag; }
  "x-stop"() { return "stopped"; }
  get count() { return 3; }
  read(name) { return this[name]; }
}
class More extends Commands { extra() { return "extra"; } hello(n) { return "more " + super.hello(n); } }
const c = new More();
for (const name of ["start", "x-stop", "extra", "hello", "shared", "nope"]) console.log(c.run(name, 1, 2));
console.log(c.read("count"), typeof c.read("start"));
const late = { value: null };
function later(box) { return box.value.shared(); }
late.value = c; console.log(later(late));
