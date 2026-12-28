const encoder = new TextEncoder();
function enc(value) { return encoder.encode(value); }
console.log(enc("ab").length, enc(12).length, enc(undefined).length, enc(null).length);
const decoder = new TextDecoder();
function dec(value, options) { return decoder.decode(value, options); }
console.log(dec(new Uint8Array([0xe2, 0x82]), { stream: true }).length, dec(new Uint8Array([0xac])), dec(undefined).length);
console.log(decoder.decode(undefined) === "", decoder.decode(new Uint16Array([0x6968])));
console.log(typeof encoder.encode("x"), encoder.encode("xyz")[2]);
