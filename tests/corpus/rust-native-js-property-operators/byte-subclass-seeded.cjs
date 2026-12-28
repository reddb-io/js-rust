'use strict';
class Packet extends Uint8Array {}
const packet = new Packet(4);
console.log(packet.length, packet.byteLength, packet[0], packet[4]);
const copy = new Packet([1, 258, -1]);
console.log(copy.length, copy[0], copy[1], copy[2], copy instanceof Packet);
