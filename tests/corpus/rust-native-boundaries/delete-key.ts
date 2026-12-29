// @rust-only
// @no-engine
const data = JSON.parse('{"x":1}');
let key: any = 'x';
console.log(delete data[key], data.x);
console.log(delete data[Symbol('key')]);
