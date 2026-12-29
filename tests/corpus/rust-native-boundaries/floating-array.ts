// @ts-nocheck
// @rust-only
// @no-engine
console.log(new Float32Array(new ArrayBuffer(16), 4, 2));
console.log(new Float32Array({length: 1, 0: 2}));
const make = Float32Array;
console.log(new make([1]));
