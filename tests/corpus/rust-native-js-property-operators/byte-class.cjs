// @rust-only
// @no-engine
class Packet extends Uint8Array {
  size() { return this.byteLength; }
}
const packet = new Packet();
console.log(packet instanceof Packet, packet instanceof Uint8Array);
console.log(packet.length, packet.byteOffset, packet.size());
function makeClass() {
  return class View extends Uint8Array {
    static label() { return "bytes"; }
  };
}
class Child extends makeClass() {}
console.log(Child.label(), new Child().length);
const { Base: Imported } = require("./named-base.cjs");
class Extended extends Imported {}
console.log(new Extended().value());
