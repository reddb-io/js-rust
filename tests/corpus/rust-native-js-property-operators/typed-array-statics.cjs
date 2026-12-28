'use strict';
// `of` and `from` on typed array constructors: digest tables, integer casts and
// state copies in checksum code.
const shifts = Uint8Array.of(7, 12, 17, 22, 5, 9, 14, 20);
console.log(shifts.length, shifts[3], shifts[8], shifts instanceof Uint8Array);

function cast(value, size) {
  switch (size) {
    case 4:
      return Int32Array.of(value)[0];
    case 2:
      return Int16Array.of(value)[0];
    default:
      return Int8Array.of(value)[0];
  }
}
console.log(cast(2 ** 31, 4), cast(40000, 2), cast(200, 1), cast(-1.9, 4));

const INIT = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
class Digest {
  state = Uint32Array.from(INIT);
  words = Int32Array.from(INIT);
  copy() {
    const state = Uint32Array.from(this.state);
    state[0] += 1;
    return state;
  }
  reset() {
    this.state = Uint32Array.from(INIT);
  }
}
const digest = new Digest();
const copy = digest.copy();
console.log(copy[0] - digest.state[0], copy.join(), digest.words.join());
digest.state[1] = 5;
digest.reset();
console.log(digest.state[1] === INIT[1], digest.state.length);
const from = Array.from;
console.log(from(digest.words)[3], from(digest.state).length);

const parts = [1, 2, 3];
console.log(Float64Array.of(...parts, 4.5).join(), Float32Array.of().length);
console.log(Uint16Array.from(new Set([5, 70000])).join());
console.log(Int32Array.from(parts, (value, index) => value * 10 + index).join());
console.log(Int8Array.from('129').join(), Int32Array.from({ length: 2, 0: 9, 1: '8' }).join());

const order = [];
const seen = (value) => {
  order.push(value);
  return value;
};
console.log(Int16Array.of(seen('7'), ...[seen(8), seen(true)], seen(null)).join(), order.join());
