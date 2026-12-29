// @ts-nocheck
// @rust-only
// @no-engine
declare global { interface Function { toString(): string; } }
export {};
console.log(JSON.parse.toString());
