// @ts-nocheck
// @rust-only
// @no-engine
const data = {value: 1};
let key: string = 'value';
data[key] = 2;
console.log(data.value, data[key]);
const sets = {value: new Set([1])};
console.log(sets[key].has(1));
