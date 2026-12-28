function read({ byteLength, byteOffset, buffer }) {
  const view = new DataView(buffer, byteOffset, byteLength);
  return [byteLength, view.getUint32(0, false), view.byteOffset, view.byteLength];
}
const bytes = new Uint8Array([9, 0, 0, 1, 2, 3, 4, 5]);
console.log(read(bytes.subarray(1, 6)).join(" "));
const whole = new Uint8Array([0, 0, 2, 0]);
console.log(read(whole).join(" "));
const other = [whole, "x"];
console.log(read(other[0]).join(" "));
function write({ buffer }) {
  const view = new DataView(buffer);
  view.setUint16(0, 0x0102);
  return view.byteLength;
}
console.log(write(whole), whole.join(","));
