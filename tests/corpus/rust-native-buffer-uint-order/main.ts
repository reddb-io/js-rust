// @rust-only
// @no-engine
import { Buffer } from "node:buffer";

const bytes = Buffer.alloc(12);
console.log(bytes.writeUInt16LE(0x1234), bytes.writeUint32LE(0x12345678, 2));
console.log(bytes.toString("hex"), bytes.readUint16LE(), bytes.readUInt32LE(2));
console.log(bytes.writeUint16LE(65535, 3), bytes.writeUInt32LE(4294967295, 5));
console.log(bytes.readUInt16LE(3), bytes.readUint32LE(5), bytes.toString("hex"));

for (let width = 1; width <= 6; width++) {
  const data = Buffer.alloc(8);
  const value = 2 ** (width * 8) - 3;
  const end = data.writeUIntLE(value, 1, width);
  console.log(width, end, data.toString("hex"), data.readUintLE(1, width));
  console.log(data.writeUintLE(5.75, 0, width), data.readUIntLE(0, width));
  console.log(data.writeUintBE(value, 1, width), data.readUintBE(1, width), data.toString("hex"));
}

const short = Buffer.alloc(2);
try { short.writeUInt16LE(65536); } catch (e: any) { console.log(e.name, e.code); }
try { short.writeUInt16LE(1, -1); } catch (e: any) { console.log(e.name, e.code); }
try { short.readUInt32LE(); } catch (e: any) { console.log(e.name, e.code); }
try { short.readUIntLE(0, 7); } catch (e: any) { console.log(e.name, e.code); }
console.log(short.toString("hex"));
