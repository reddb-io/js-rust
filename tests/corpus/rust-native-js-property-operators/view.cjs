// @rust-only
// @no-engine
function change(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  view.setUint8(0, 42);
  return view.getUint8(0);
}
const raw = new Uint8Array([1, 2, 3]);
console.log(change(raw.subarray(1)), raw[0], raw[1]);
const backing = new ArrayBuffer(4);
const first = new DataView(backing);
const second = new DataView(backing, 1, 2);
first.setUint8(1, 7);
console.log(second.getUint8(0));
