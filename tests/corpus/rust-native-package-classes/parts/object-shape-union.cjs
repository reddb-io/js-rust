function make(kind) {
  if (kind === 0) return { n: 1, get() { return this.n; }, set(v) { this.n = v; return this; } };
  if (kind === 1) return { n: 2, label: "x", get() { return this.n * 10; }, set(v) { this.n = v + 1; return this; } };
  return new Map([["n", 3]]);
}
const a = make(0), b = make(1);
console.log(a.get("n"), b.get("n"));
console.log(a.set("n", 5) === a);
class Dog { name = "dog"; speak() { return this.name + " woof"; } }
class Cat { name = "cat"; lives = 9; speak() { return this.name + " meow " + this.lives; } }
const pet = (n) => (n ? new Dog() : new Cat());
console.log(pet(1).speak(), pet(0).speak());
const either = (n) => (n ? "text" : [3, 1, 2]);
console.log(either(1).length, either(0).slice(1).length, either(1).indexOf("x"));
