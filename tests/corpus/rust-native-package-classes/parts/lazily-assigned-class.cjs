var __defProp = Object.defineProperty;
var __name = (target, value) => __defProp(target, "name", { value, configurable: true });
var HostRef, Tag;
function init() {
  HostRef = typeof ReadableStream === "function" ? ReadableStream : function () {};
  Tag = class extends HostRef {
    static { __name(this, "ChecksumStream"); }
    static label = "tagged";
    constructor() { super(); this.extra = 1; }
    describe() { return "described"; }
  };
}
init();
const value = {};
Object.setPrototypeOf(value, Tag.prototype);
console.log(value.describe(), value instanceof Tag, Tag.name, Tag.label);
console.log(Object.getPrototypeOf(Tag.prototype) === HostRef.prototype, typeof Tag, Tag.prototype.constructor === Tag);
