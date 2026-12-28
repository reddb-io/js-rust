"use strict";
// A class expression that extends a stream through a module object.
var stream_1 = require("stream");
var StringWriter = class extends stream_1.Writable {
  constructor(maxByteLength = 1024) { super(); this.maxByteLength = maxByteLength; this.byteLength = 0; this.bufs = []; }
  _write(chunk, _, callback) {
    if (!(chunk instanceof Buffer)) { callback(new Error("expects Buffer")); return; }
    if (this.byteLength + chunk.byteLength > this.maxByteLength) { callback(new Error("exceeded")); return; }
    this.byteLength += chunk.byteLength; this.bufs.push(chunk); callback(null);
  }
  getText(encoding) { return Buffer.concat(this.bufs).toString(encoding); }
};
const writer = new StringWriter(8);
writer.on("error", (error) => console.log("error", error.message));
writer.on("finish", () => console.log("finish", writer.getText("utf8")));
writer.write("abc"); writer.write(Buffer.from("def")); writer.end();
const small = new StringWriter(2);
small.on("error", (error) => console.log("small", error.message, small.byteLength));
small.write("abc");
