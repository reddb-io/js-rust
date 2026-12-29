// Classes reached through untyped values: static methods and getters, inherited
// function members, own keys and the identity of `Function`.
{
  class Base {
    static kind = "base";
    static make() { return new this(); }
  }
  class Derived extends Base {}
  class Own { static hasOwnProperty(key) { return "mine:" + key; } }
  const table = { Base, Derived };
  const list = [];
  for (const key of Object.keys(table)) list.push(table[key]);
  function tag(ctor, id) {
    if (!ctor.hasOwnProperty?.("shapeId")) ctor.shapeId = id;
    return ctor.shapeId;
  }
  console.log(tag(Base, "a"), tag(Derived, "b"), tag(Base, "c"), tag(Derived, "d"));
  for (const ctor of list) {
    console.log(ctor.hasOwnProperty("kind"), ctor.hasOwnProperty("make"), ctor.hasOwnProperty("shapeId"), ctor.hasOwnProperty("missing"));
    console.log(ctor.hasOwnProperty("name"), ctor.hasOwnProperty("prototype"), ctor.hasOwnProperty("length"));
    console.log(ctor.constructor === Function, "hasOwnProperty" in ctor, "shapeId" in ctor, "missing" in ctor);
    console.log(Object.keys(ctor).join());
  }
  const erased = { own: Own };
  console.log(erased["own"].hasOwnProperty("x"));
  console.log(list[0].isPrototypeOf(list[1]), list[1].isPrototypeOf(list[0]));
}
{
  class Base {
    static kind = "base";
    static count = 0;
    static make() { return new this(); }
    static again() { return Base.make(); }
    static describe(prefix, suffix = "!") { this.count++; return prefix + this.kind + suffix; }
    static get label() { return "<" + this.kind + ">"; }
    static later() { return [1, 2].map((n) => n + ":" + Base.kind + this.kind); }
    static async load(x) { return this.kind + x; }
    static unused() { return 1; }
    hi() { return "hi " + this.constructor.name; }
  }
  class Derived extends Base { static kind = "derived"; static again() { return "own"; } }
  const Named = class _Named { static self() { return _Named; } static of(v) { const n = new _Named(); n.v = v; return n; } };
  const table = { Base, Derived, Named };
  const pick = (name) => table[name];
  for (const name of ["Base", "Derived"]) {
    const ctor = pick(name);
    console.log(typeof ctor.make, ctor.kind, ctor.label, ctor.make === ctor.make, ctor.make.name, ctor.describe.length);
    console.log("make" in ctor, ctor.hasOwnProperty("make"), Object.keys(ctor).join());
    console.log(ctor.make().hi(), typeof ctor.again() === "string" ? ctor.again() : ctor.again().hi());
    console.log(ctor.describe("a"), ctor.describe("b", "?"), ctor.count, ctor.later().join());
  }
  const named = pick("Named");
  console.log(named.self() === named, named.of(4).v, named.of(5) instanceof named);
  const { describe } = pick("Base");
  try { describe("x"); } catch (error) { console.log(error instanceof TypeError); }
  console.log(describe.call(pick("Derived"), "x"));
  pick("Base").make = () => ({ hi: () => "patched" });
  console.log(pick("Derived").make().hi(), Object.keys(pick("Base")).join());
  pick("Derived").load("+").then((value) => console.log(value));
}
{
  class C {}
  const t = { C, f() {} };
  for (const k of Object.keys(t)) {
    const v = t[k];
    console.log(v.constructor === Function, v.constructor.name, typeof v.constructor);
    const c = v.constructor;
    console.log(c === Function, Object.is(c, Function));
  }
  const again = Function;
  console.log(again === Function, typeof Function, Function === globalThis.Function, Function.name);
  console.log((() => 1) instanceof Function, t.f instanceof Function, ({}) instanceof Function);
  console.log(Function.prototype === Object.getPrototypeOf(t.f));
  class D extends C {}
  console.log(Object.getPrototypeOf(C) === Function.prototype, Object.getPrototypeOf(D) === C);
  let chain = 0;
  for (let p = Object.getPrototypeOf({ D }.D); p; p = Object.getPrototypeOf(p)) chain++;
  console.log(chain, Object.getPrototypeOf(Function.prototype) === Object.prototype);
}
{
  // Static members read the variables of the function enclosing their class.
  function build(tag, list) {
    let count = 0;
    const bump = () => ++count;
    class Local {
      static tag() { return tag; }
      static get size() { return list.length; }
      static next() { bump(); return tag + bump(); }
      static each(fn) { return list.map((item) => fn(item + tag)); }
      static plain() { return 7; }
      own() { return tag + "!" + list.length; }
    }
    return Local;
  }
  const first = build("t", ["a"]);
  const second = build("u", ["b", "c"]);
  const table = { first, second };
  for (const key of Object.keys(table)) {
    const ctor = table[key];
    console.log(ctor.plain(), ctor.tag(), ctor.size, ctor.next(), ctor.next());
    console.log(ctor.each((text) => text.toUpperCase()).join(), new ctor().own());
    console.log("tag" in ctor, ctor.hasOwnProperty("tag"), "size" in ctor, "none" in ctor);
  }
  {
    const erased = { first };
    const { tag } = erased[Object.keys(erased)[0]];
    console.log(tag(), tag.name);
  }
  function outer(label) {
    class Base { static label() { return label; } static make() { return new this(); } hi() { return "base " + label; } }
    class Derived extends Base { hi() { return "derived " + super.hi(); } }
    return { Base, Derived };
  }
  for (const classes of [outer("x"), outer("y")]) {
    for (const name of Object.keys(classes)) {
      const ctor = classes[name];
      console.log(name, ctor.label(), ctor.make().hi());
    }
  }
}
