abstract class Shape {
  readonly kind: string;
  constructor(public name: string) {
    if (new.target === Shape) throw new TypeError("Shape is abstract");
    this.kind = new.target.name;
  }
}
class Square extends Shape { constructor() { super("sq"); } }
class HttpError extends Error {
  constructor(message: string) { super(message); this.name = new.target.name; }
}
class NotFound extends HttpError {}
console.log(new Square().kind, new Square().name);
console.log(new NotFound("x").name, new HttpError("y").name, String(new NotFound("z")));
export {};
