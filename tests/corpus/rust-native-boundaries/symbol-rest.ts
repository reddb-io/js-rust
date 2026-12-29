// @ts-nocheck
// @rust-only
// @no-engine
const key = Symbol('key');
const obj: any = {};
const { [key]: value, ...rest } = obj;
console.log(value, rest);
