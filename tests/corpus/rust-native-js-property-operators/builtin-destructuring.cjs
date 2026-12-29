// @rust-only
// @no-engine
// Object patterns over built-in instances read their ordinary members.
function lengths(chunk) {
  let { byteLength } = chunk;
  const { length, byteOffset } = chunk;
  return [byteLength, length, byteOffset].join();
}
const bytes = new Uint8Array([1, 2, 3, 4]);
console.log("bytes", lengths(bytes), lengths(bytes.subarray(1, 3)));
console.log("buffer", lengths(Buffer.from("hello").subarray(1)) !== "");

const { byteLength: direct } = new Uint8Array(6);
console.log("direct", direct);

// The destructured length stays numeric in later arithmetic.
class Counter {
  total = 0;
  update(chunk) {
    let { byteLength } = chunk;
    this.total += byteLength;
    let position = 0;
    let sum = 0;
    while (byteLength > 0) {
      sum += chunk[position++];
      byteLength--;
    }
    return [this.total, sum].join();
  }
}
const counter = new Counter();
console.log("accumulate", counter.update(new Uint8Array([1, 2, 3])), counter.update(new Uint8Array([4, 5])));

const map = new Map([["a", 1]]);
const set = new Set([1, 2]);
const { size } = map;
const { size: members } = set;
console.log("collections", size, members);

const { source, flags } = /ab+c/gi;
console.log("regex", source, flags);
