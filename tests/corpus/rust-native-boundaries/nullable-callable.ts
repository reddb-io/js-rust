// @rust-only
// @no-engine
class C { callback!: () => number; }
const c = new C();
const value = c.callback;
console.log(value);
c.callback = () => 7;
const present = c.callback;
console.log(value, present());
