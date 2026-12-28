// Methods extracted from an erased instance are function objects with a
// name, a length and their own properties.
{
  class Base { other(a, b) { return a + b; } }
  const m = Base.prototype.other;
  console.log(typeof m, m.name);
  const bag = { m };
  const q = bag[Object.keys(bag)[0]];
  console.log(q.name);
  console.log(q.length);
  const inst = { i: new Base() }[Object.keys({ i: 1 })[0]];
  console.log(inst.other.name, inst.other.length);
  class Wide { one(a, b = 2, c) {} get two() { return 1; } async three(...rest) {} *four(x) {} "five six"(x, y, z) {} }
  const w = { w: new Wide() }[Object.keys({ w: 1 })[0]];
  console.log(typeof w.one, typeof w.three, typeof w.four, typeof w["five six"]);
  for (const key of ["one", "three", "four", "five six"]) { const f = w[key]; console.log(f.name, f.length, Object.keys(f).length, f.hasOwnProperty("name")); }
  w.one.extra = 1;
  console.log(Object.keys(w.one).join(), Wide.prototype.one.extra, JSON.stringify(Object.getOwnPropertyDescriptor(w.one, "name")));
}
{
  class Wide { one() { return 1; } }
  const w = { w: new Wide() }[Object.keys({ w: 1 })[0]];
  const before = w.one;
  before.extra = 1;
  const P = Wide.prototype;
  console.log(before === w.one, before === P.one, w.one === P.one, w.one.extra, P.one.extra, Wide.prototype.one.extra, before.extra);
}
{
  class Wide { one() { return 1; } }
  const w = { w: new Wide() }[Object.keys({ w: 1 })[0]];
  w.one.extra = 1;
  console.log(w.one.extra);
  console.log(Object.keys(w.one).join());
  const P = Wide.prototype;
  console.log(w.one.extra);
  console.log(P.one.extra);
}
