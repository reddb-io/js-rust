// @rust-only
// @no-engine
class Sync { *[Symbol.iterator]() { yield 1; } }
class Async { async *[Symbol.asyncIterator]() { yield 1; } }
class Direct { [Symbol.iterator]() { return 1; } }
const first = new Sync()[Symbol.iterator]();
console.log(first.next().value);
const second = new Async()[Symbol.asyncIterator]();
second.next().then(result => console.log(result.value));
const method = new Direct()[Symbol.iterator];
const value: any = new Direct();
console.log(method, value[Symbol.iterator], [value]);
console.log(method.name, value[Symbol.iterator].name, method === value[Symbol.iterator]);
