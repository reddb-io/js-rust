// @ts-nocheck
// @rust-only
// @no-engine
const keys = Object.keys;
console.log(keys({ x: 1 }));
console.log(Object.keys(function f() { return 1; }));
console.log(Object.keys({ get x() { return 1; } }));
