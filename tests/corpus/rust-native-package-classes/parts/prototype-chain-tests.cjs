class Base { hi() { return "hi " + this.tag; } }
class Child extends Base {}
console.log(Child.prototype instanceof Base, Base.prototype instanceof Base, Child.prototype instanceof Child);
const plain = { tag: "plain" };
console.log(plain instanceof Base);
Object.setPrototypeOf(plain, Child.prototype);
console.log(plain instanceof Base, plain instanceof Child, plain.hi());
const made = Object.create(Base.prototype);
made.tag = "made";
console.log(made instanceof Base, made instanceof Child, made.hi());
console.log(Base.prototype.isPrototypeOf(plain), Child.prototype.isPrototypeOf(made), Object.getPrototypeOf(made) === Base.prototype);
