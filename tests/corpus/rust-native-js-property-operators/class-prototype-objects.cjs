// The prototype object of a compiled class: its methods, inherited members,
// aliases, borrowed calls and references made while the class is defined.
const holder = {};
const key = Symbol("key");
const Late = class _Late {
  static probe = typeof _Late.prototype.hasOwnProperty;
  run() { return typeof _Late.prototype.run + typeof _Late.prototype.missing; }
  [key]() { return _Late.prototype.hasOwnProperty("run"); }
};
console.log(Late.probe, new Late().run(), new Late()[key]());
var Outer = class _Outer {
  static check(value) { return _Outer.prototype.isPrototypeOf(value) && _Outer.prototype.constructor === _Outer; }
};
console.log(Outer.check(new Outer()), Outer.check({}));
if (typeof Late.prototype.run === "function" && Late.prototype.run) console.log("has run");
{
  class Base {
    greet() { return "base " + this.tag; }
    shared() { return "shared"; }
  }
  class Child extends Base {
    constructor(tag) { super(); this.tag = tag; }
    greet() { return "child:" + Child.prototype.shared.call(this) + ":" + Base.prototype.greet.call(this); }
    static [Symbol.hasInstance](value) { return this.prototype.isPrototypeOf(value) || value === "child"; }
  }
  const child = new Child("c");
  console.log(child.greet(), child instanceof Child, "child" instanceof Child, {} instanceof Child);
  const proto = Child.prototype;
  console.log(typeof proto.greet, typeof proto.shared, typeof proto.nothing, proto.constructor === Child);
  console.log(Object.getPrototypeOf(proto) === Base.prototype, Object.getPrototypeOf(child) === proto);
  console.log(proto.hasOwnProperty("greet"), proto.hasOwnProperty("shared"), "shared" in proto);
  console.log(proto.greet === Child.prototype.greet, Base.prototype.greet === proto.greet, child.greet === proto.greet);
  console.log(Object.keys(proto).length);
  function borrow(from, name, self) { return from[name].call(self); }
  console.log(borrow(Base.prototype, "greet", { tag: "borrowed" }));
  if (Base.prototype.greet && !Base.prototype.missing) console.log(Base.prototype.greet.name, Base.prototype.greet.length);
  const { shared } = Base.prototype;
  console.log(shared());
}
{
  class Base { shared() { return "shared"; } other(a, b) { return a + b; } }
  const proto = Base.prototype;
  console.log(proto.other.length, proto["shared"].name, proto.other(1, 2));
  const { shared } = Base.prototype;
  console.log(shared());
  const { other: renamed } = proto;
  console.log(renamed(2, 3));
  class Fluent {
    constructor() { this.items = []; }
    add(item) { this.items.push(item); return this; }
    self() { return this; }
  }
  console.log(Fluent.prototype.self() === Fluent.prototype, Base.prototype.other(3, 4));
  const bound = Fluent.prototype.add.bind(new Fluent());
  console.log(bound("a").add("b").items.join());
  console.log(Fluent.prototype.add.call({ items: ["z"] }, "y").items.join());
  class Other extends Fluent { add(item) { return Fluent.prototype.add.call(this, item + "!"); } }
  console.log(new Other().add("q").items.join());
  Fluent.prototype.add = function (item) { this.items.push("patched " + item); return this; };
  console.log(new Fluent().add("w").items.join(), Fluent.prototype.add.length);
}
{
  class Base { shared() { return "shared"; } other(a, b) { return a + b; } }
  const proto = Base.prototype;
  console.log(proto.other.length, proto["shared"].name, proto.other(1, 2));
  const { shared } = Base.prototype;
  console.log(shared());
  const { other: renamed } = proto;
  console.log(renamed(2, 3));
  class Fluent {
    constructor() { this.items = []; }
    add(item) { this.items.push(item); return this; }
    self() { return this; }
  }
  console.log(Fluent.prototype.self() === Fluent.prototype, Base.prototype.other(3, 4));
  const bound = Fluent.prototype.add.bind(new Fluent());
  console.log(bound("a").add("b").items.join());
  console.log(Fluent.prototype.add.call({ items: ["z"] }, "y").items.join());
  class Other extends Fluent { add(item) { return Fluent.prototype.add.call(this, item + "!"); } }
  console.log(new Other().add("q").items.join());
}
