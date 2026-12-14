// @rust-only
// @no-engine
function make(factory, input) {
  return new factory.Array(input);
}
const factory = { Array: Uint8Array };
const bytes = make(factory, 5);
bytes[2] = 150;
console.log(bytes.length, bytes[0], bytes[2]);
const copy = make(factory, [256, 511, 3]);
console.log(copy.length, copy[0], copy[1], copy[2]);
const slice = factory.Array.prototype.subarray;
const view = slice.call(bytes, 1, 4);
view[0] = 9;
console.log(view.length, view[1], bytes[1]);
function localBuffer(Buffer) {
  return typeof Buffer;
}
const packet = Buffer.alloc(2);
console.log(typeof Buffer, packet.length, packet[0], localBuffer("local"));
