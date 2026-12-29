// @rust-only
// @no-engine
const key = Symbol.for('resource');
class Custom { [key]() { return 1; } }
console.log(new Custom()[key]());
class Static { static [Symbol.iterator]() { return 2; } }
class Getter { get [Symbol.iterator]() { return 3; } }
console.log(Static[Symbol.iterator](), new Getter()[Symbol.iterator]);
const value = { [Symbol.iterator]: 1 };
console.log(value);
const { iterator } = Symbol;
console.log(iterator);
const obj = { [Symbol('key')]: 1 };
console.log(obj);
const factory = Symbol;
console.log(factory('key'));
