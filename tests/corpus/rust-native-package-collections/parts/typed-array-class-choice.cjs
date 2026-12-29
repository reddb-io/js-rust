var isPosInt = (n) => n && n === Math.floor(n) && n > 0 && isFinite(n);
var getUintArray = (max) => !isPosInt(max) ? null : max <= Math.pow(2, 8) ? Uint8Array : max <= Math.pow(2, 16) ? Uint16Array : max <= Math.pow(2, 32) ? Uint32Array : max <= Number.MAX_SAFE_INTEGER ? ZeroArray : null;
var ZeroArray = class extends Array {
  static { Object.defineProperty(this, "name", { value: "ZeroArray", configurable: true }); }
  constructor(size) { super(size); this.fill(0); }
};
var Stack = class {
  constructor(max) {
    if (max === 0) return [];
    const UintArray = getUintArray(max);
    this.heap = new UintArray(max);
    this.length = 0;
  }
  push(n) { this.heap[this.length++] = n; }
  pop() { return this.heap[--this.length]; }
};
const stack = new Stack(4);
stack.push(3); stack.push(300);
console.log(stack.pop(), stack.pop(), stack.length, stack.heap.length);
const wide = new Stack(1000);
wide.push(300);
console.log(wide.pop(), new Stack(0).length);
const zero = new ZeroArray(3);
zero[1] = 5;
console.log(zero.length, zero.join(), Array.isArray(zero), zero instanceof ZeroArray, zero instanceof Array, zero.map((x) => x + 1).join());
