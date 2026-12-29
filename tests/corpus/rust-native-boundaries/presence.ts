// @ts-nocheck
// @rust-only
// @no-engine
const key = Symbol('field');
console.log(key in { [key]: 1 });
console.log('constructor' in { __proto__: null });
const data = {};
Object.setPrototypeOf(data, { inherited: 1 });
console.log('inherited' in data);
console.log('field' in new Proxy({}, { has() { return true; } }));
class Packet { field = 1; }
console.log('field' in new Packet());
const proxy = new Proxy({}, { has(target, field) { return field === key; } });
console.log(key in proxy, 'other' in proxy);
