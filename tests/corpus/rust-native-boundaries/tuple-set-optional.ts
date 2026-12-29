// @ts-nocheck
// @rust-only
// @no-engine
const source: [number?] = [];
const target = new Uint8Array([7, 8]);
target.set(source);
console.log(target[0], target[1]);
