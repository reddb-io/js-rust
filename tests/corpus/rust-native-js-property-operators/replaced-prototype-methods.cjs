// Methods replaced on a prototype while instances exist. Every later call
// observes the live function: typed, erased, inherited and through `this`.
{
  class Base {
    constructor(tag) { this.tag = tag; }
    greet(suffix) { return "base " + this.tag + suffix; }
    twice() { return this.greet("1") + "|" + this.greet("2"); }
    untouched() { return "same " + this.tag; }
  }
  class Child extends Base {}
  class Own extends Base { greet(suffix) { return "own " + this.tag + suffix; } }
  const base = new Base("b");
  const child = new Child("c");
  const own = new Own("o");
  const erased = { base, child, own };
  const all = (label) => {
    console.log(label, base.greet("!"), child.greet("!"), own.greet("!"), child.twice());
    for (const key of Object.keys(erased)) console.log(key, erased[key].greet("?"), erased[key].untouched());
  };
  all("before");
  const original = Base.prototype.greet;
  const extracted = child.greet;
  Base.prototype.greet = function (suffix) { return "patched(" + original.call(this, suffix) + ")"; };
  all("after");
  console.log(extracted === original, child.greet === Base.prototype.greet, child.greet !== original, typeof child?.greet("."));
  console.log(extracted.call({ tag: "foreign" }, "."), child?.greet("."));
  Child.prototype.greet = () => "child only";
  console.log(child.greet(), base.greet("."), own.greet("."));
  Base.prototype.greet = original;
  console.log(base.greet("."), child.greet());
}
{
  class Fluent {
    constructor() { this.items = []; }
    add(item) { this.items.push(item); return this; }
  }
  console.log(new Fluent().add("v").items.join(), typeof Fluent.prototype.add);
  Fluent.prototype.add = function (item) { this.items.push("patched " + item); return this; };
  console.log(new Fluent().add("w").items.join(), Fluent.prototype.add.length);
}
{
  class Base { greet(suffix) { return "base " + suffix; } }
  class Own extends Base { greet(suffix) { return "own " + suffix; } }
  const base = new Base();
  const own = new Own();
  console.log(base.greet("!"), own.greet("!"));
  const original = Base.prototype.greet;
  Base.prototype.greet = function (suffix) { return "patched " + original.call(this, suffix); };
  console.log(base.greet("!"), own.greet("!"));
}
