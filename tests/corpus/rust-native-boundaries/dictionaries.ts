// @ts-nocheck
// @rust-only
// @no-engine
interface Mixed { [key: number]: string; label: string }
const mixed: Mixed = { 2: 'two', label: 'name' };
console.log(mixed.label, mixed[2]);
const symbols: Record<symbol, string> = {};
console.log(symbols);
const functions: Record<number, () => number> = { 2: () => 2 };
console.log(functions, functions[2]());
const words: Record<number, string> = { 2: 'two' };
const value: string = words[99];
const key = { toString() { return '2'; } };
console.log(value, words[key], words[Symbol('key')]);
console.log('object', { value: 1 });
