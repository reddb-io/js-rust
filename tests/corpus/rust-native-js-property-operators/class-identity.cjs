"use strict";

// Instances share their class's prototype object, derived prototypes chain to
// their parent's, and a factory class's own name stays its own in an
// inherited static method.
class Plain {}
console.log(Plain.prototype === Object.getPrototypeOf(new Plain()));

class Parent {
  hi() {
    return "parent";
  }
}
class Child extends Parent {}
const child = new Child();
const proto = Object.getPrototypeOf(child);
console.log(proto === Child.prototype, proto === Parent.prototype);
console.log(Object.getPrototypeOf(proto) === Parent.prototype, proto.constructor === Child);
console.log(Object.getPrototypeOf(Parent.prototype) === Object.prototype);

function isPlain(value) {
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}
console.log(isPlain(child), isPlain({}), isPlain(new Plain()));

function bind() {
  return class Twin {
    static f() {
      return Twin.g();
    }
    static g() {
      return "inner";
    }
    static mark(o) {
      o.own = Twin.prototype === Object.getPrototypeOf(new Twin());
      return o;
    }
  };
}
class Twin extends bind() {
  static g() {
    return "outer";
  }
}
console.log(Twin.f(), Twin.mark({}).own);
