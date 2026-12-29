// @rust-only
// @no-engine
const C = WeakSet;
const key = { x: 1 };
const set = new C([key]);
console.log(set.has(key), set.has({ x: 1 }));
