// @rust-only
// @no-engine
// 64-bit DataView accessors exchange bigints, wrapping modulo 2^64.
const view = new DataView(new ArrayBuffer(16));
view.setBigUint64(0, 18446744073709551615n);
view.setBigInt64(8, -2n, true);
console.log(view.getBigUint64(0), view.getBigInt64(0));
console.log(view.getBigInt64(8, true), view.getBigUint64(8, true), view.getUint32(12, true));
view.setBigUint64(0, 1n << 70n);
console.log(view.getBigUint64(0));
view.setBigUint64(0, -1n);
console.log(view.getBigUint64(0, false), view.getUint8(0));
try {
  view.getBigUint64(9);
} catch (error) {
  console.log(error.constructor.name);
}
