// @rust-only
// @no-engine
import { Buffer } from 'node:buffer';

console.log(Buffer.byteLength(new Uint8Array([1])));
const filled = Buffer.alloc(2, 7);
const alloc = Buffer.allocUnsafe;
const slow = Buffer.allocUnsafeSlow(1);
console.log(filled.readUInt8(0), Buffer.alloc(1).buffer.byteLength, slow.length, alloc(1).length);
const value = Buffer.alloc(1);
value[0] = 4;
console.log(value[0]);
