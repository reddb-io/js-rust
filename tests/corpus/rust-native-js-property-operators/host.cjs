// @rust-only
// @no-engine
const Base = typeof ReadableStream === "function" ? ReadableStream : function () {};
class Tag extends Base {}
const value = {};
Object.setPrototypeOf(value, Tag.prototype);
console.log(Object.getPrototypeOf(value) === Tag.prototype);
console.log(Object.getPrototypeOf(Tag.prototype) === Base.prototype);
