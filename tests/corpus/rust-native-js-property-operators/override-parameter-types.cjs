// Overrides whose callers pass other types, or fewer arguments.
{
  class Shape {
    describe(label) { return "shape " + label; }
    scale(factor, origin) { return "scale " + factor + " " + (origin === undefined ? "none" : origin.x); }
    add(value) { return [value]; }
  }
  class Circle extends Shape {
    describe(label) { return "circle " + (label === undefined ? "?" : label.length); }
    scale(factor, origin, extra) { return "circle " + factor * 2 + " " + typeof origin + " " + typeof extra; }
    add(value) { return [value, value]; }
  }
  class Dot extends Circle { describe(label) { return "dot/" + super.describe(label); } }
  const shapes = [new Shape(), new Circle(), new Dot()];
  for (const shape of shapes) {
    console.log(shape.describe("abc"), shape.describe());
    console.log(shape.scale(2, { x: 1 }), shape.scale(3));
    console.log(shape.add(1).length, shape.add("s").join());
  }
  console.log(new Circle().describe("only"), new Circle().scale(1, { x: 5 }, true), new Dot().describe("zz"));
}
{
  class Base { constructor(tag) { this.tag = tag; } greet(suffix) { return "base " + this.tag + suffix; } twice() { return this.greet("1") + "|" + this.greet("2"); } }
  class Child extends Base {}
  class Own extends Base { greet(suffix) { return "own " + this.tag + suffix; } }
  const base = new Base("b"); const child = new Child("c"); const own = new Own("o");
  console.log(base.greet("!"), child.greet("!"), own.greet("!"), child.twice());
  console.log(child.greet("q"));
  if (own.tag === "zz") child.greet();
}
