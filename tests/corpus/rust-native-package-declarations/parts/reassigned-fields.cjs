class A {
  constructor() { this.size = 1; this.mode = "x"; }
  grow() { this.size = this.size + "px"; this.mode = 7; return this; }
  text() { return typeof this.size === "string" ? this.size.toUpperCase() : this.size + 1; }
}
console.log(new A().text(), new A().grow().text());
class B {
  size = 1;
  set(v) { this.size = v ? "big" : [1]; return this; }
  get() { return this.size.length; }
}
console.log(new B().set(0).get(), new B().set(1).get(), new B().get());
