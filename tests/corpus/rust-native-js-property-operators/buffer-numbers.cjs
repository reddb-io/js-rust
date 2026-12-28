"use strict";

// Buffer numeric accessors on typed and erased receivers, including the
// range errors, match Node.
function frame() {
  const out = Buffer.alloc(32);
  const ends = [
    out.writeInt8(-2, 0),
    out.writeInt16BE(-300, 1),
    out.writeInt16LE(-300, 3),
    out.writeInt32BE(-70000, 5),
    out.writeInt32LE(-70000, 9),
    out.writeFloatBE(1.5, 13),
    out.writeDoubleLE(Math.PI, 17),
    out.writeIntBE(-5, 25, 3),
    out.writeIntLE(-5, 28, 3),
  ];
  console.log(ends.join(" "), out.toString("hex"));
  console.log(
    out.readInt8(0),
    out.readInt16BE(1),
    out.readInt16LE(3),
    out.readInt32BE(5),
    out.readInt32LE(9),
    out.readFloatBE(13),
    out.readDoubleLE(17),
    out.readIntBE(25, 3),
    out.readIntLE(28, 3),
  );
  const one = Buffer.alloc(4);
  one.writeInt32BE(-1);
  console.log(one.readInt32BE(), one.readUInt32LE());
  console.log(Buffer.isBuffer(one), one instanceof Uint8Array, one.length);
}

function erased(buffer) {
  console.log(
    buffer.writeInt32BE(-559038737, 0),
    buffer.writeUInt32LE(3735928559, 4),
    buffer.writeDoubleBE(-2.25, 8),
  );
  console.log(
    buffer.readInt32BE(0),
    buffer.readUInt32LE(4),
    buffer.readInt16LE(4),
    buffer.readUInt16LE(4),
    buffer.readDoubleBE(8),
    buffer.readUIntBE(0, 3),
    buffer.readIntLE(0, 3),
  );
}

function refused(run) {
  try {
    run();
  } catch (error) {
    console.log(error.name, error.code, error.message);
  }
}

frame();
erased(Buffer.alloc(16));
refused(() => Buffer.alloc(4).writeInt16BE(40000, 0));
refused(() => Buffer.alloc(4).writeInt8(-200));
refused(() => Buffer.alloc(4).readInt32BE(1));
refused(() => Buffer.alloc(2).writeFloatLE(1, 0));
