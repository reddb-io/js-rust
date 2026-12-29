'use strict';
// A class extending a parameter acquires a fresh identity on each call.
const Mixin = (klass) => class extends klass {
  pipe() {
    return 'piped';
  }
};
class Base {
  hello() {
    return 'hello';
  }
}
console.log(typeof Mixin);
if (process.argv[2] === 'apply') {
  const Piped = Mixin(Base);
  console.log(new Piped().pipe(), new Piped().hello());
  const Again = Mixin(Base);
  const instance = new Piped();
  console.log(Piped !== Again, instance instanceof Base, instance instanceof Again);
  console.log(instance instanceof Piped, Piped.prototype !== Again.prototype);
  console.log(Object.getPrototypeOf(Piped) === Base, Object.getPrototypeOf(Piped.prototype) === Base.prototype);
}
if (process.argv[2] === 'ambiguous') {
  const Unknown = (Parent) => class extends Parent {};
  class Other {}
  Unknown(Base);
  Unknown(Other);
}
