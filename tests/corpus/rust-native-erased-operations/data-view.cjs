const bytes = new Uint8Array(20);
let cached = null;
function memory() {
  if (cached === null || cached.buffer !== bytes.buffer) {
    cached = new DataView(bytes.buffer, 2, 16);
  }
  return cached;
}
function readWrite(view) {
  console.log(view === memory(), view.buffer === bytes.buffer, view.byteOffset, view.byteLength);
  console.log(view.buffer === new Uint8Array(20).buffer);
  console.log(typeof view.getUint32, view.getUint32.length, view.setInt32.length);
  console.log(view.setInt32(0, -2, true), view.getUint32(0, true), view.getInt32(0));
  console.log(bytes[2], bytes[5], view.getUint8(0), view.getInt8(1));
  view.setUint16(4, 0x1234);
  console.log(view.getUint16(4, true), view.getInt16(4));
  view.setFloat32(1, 1.5, true);
  view.setFloat64(8, -0.25);
  console.log(view.getFloat32(1, true), view.getFloat64(8));
  view.setBigInt64(8, -1n, true);
  console.log(view.getBigUint64(8), view.getBigInt64(8, true));
  try {
    view.getUint32(13);
  } catch (error) {
    console.log(error.name, error.message);
  }
}
readWrite(memory());
