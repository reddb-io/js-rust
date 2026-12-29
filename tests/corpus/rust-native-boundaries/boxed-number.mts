// @rust-only
// @no-engine
const C = Number;
const boxed = new C(1);
console.log(boxed.valueOf(), Number.prototype.valueOf.call(1));
const S = String;
const B = Boolean;
const alias = C;
console.log(new S(7).valueOf(), new B(0).valueOf(), new alias(9).valueOf());
