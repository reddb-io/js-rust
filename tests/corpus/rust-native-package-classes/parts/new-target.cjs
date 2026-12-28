class Shape {
  constructor(name) {
    if (new.target === Shape) throw new TypeError("Shape is abstract");
    this.name = name; this.kind = new.target.name;
    const later = () => new.target === Square;
    this.square = later();
  }
  method() { return new.target; }
}
class Square extends Shape { constructor() { const seen = new.target.name; super("sq"); this.seen = seen; } }
class Circle extends Shape {}
try { new Shape("x"); } catch (error) { console.log(error.name, error.message); }
const s = new Square(), c = new Circle("c");
console.log(s.kind, s.square, s.seen, c.kind, c.square, c.name, s.method());
var box = {}; box.Circle = Circle;
console.log(new box.Circle("z").kind);
