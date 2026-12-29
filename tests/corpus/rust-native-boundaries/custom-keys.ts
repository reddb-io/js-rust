// @rust-only
// @no-engine
const object: any = { keys: () => ['custom'] };
const keys = [...object.keys()];
console.log(keys.length, keys[0]);
