const { createHash } = require("crypto");

class Hasher {
  hash = createHash("md5");
  update(data) {
    this.hash.update(data);
  }
  digest() {
    const buf = this.hash.copy().digest();
    return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
  }
  reset() {
    this.hash = createHash("md5");
  }
}

const h = new Hasher();
h.update("abc");
const first = h.digest();
h.update("def");
const second = h.digest();
console.log(first.length, first[0], second[0], Buffer.from(second).toString("hex"));
const running = createHash("sha256").update("x");
const fork = running.copy();
fork.update("y");
console.log(running.digest("hex"));
console.log(fork.digest("hex"));
