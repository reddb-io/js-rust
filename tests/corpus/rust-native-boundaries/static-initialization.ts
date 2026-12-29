// @ts-nocheck
// @rust-only
// @no-engine
class Deferred {
  static value = async function() { return this; };
}
Deferred.value().then(receiver => console.log(receiver === Deferred));

class Callable {
  static fn = () => 1;
  static method() {}
}
const fn = Callable.fn;
console.log(typeof fn, fn());

class Mixed {
  static value = 1;
  static method() { return 2; }
}
const erased: any = Mixed;
console.log(typeof erased, erased.value, erased.method());
