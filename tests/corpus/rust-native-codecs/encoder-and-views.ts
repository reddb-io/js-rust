// @rust-only
// @no-engine
export {};

const utf16 = new TextDecoder('utf-16le');
const fatal = new TextDecoder('utf-8', { fatal: true });
const decoder = new TextDecoder();
console.log(utf16.decode(new Uint8Array([65, 0])), fatal.decode(new Uint8Array([66])));
console.log(decoder.decode(new Uint8Array(), { stream: true }));
const encoder = new TextEncoder();
const bytes = new Uint8Array(1);
const encoded = encoder.encodeInto('x', bytes);
console.log(encoded.read, encoded.written, bytes[0], encoder.encode(undefined).length);
bytes[0] = 2;
console.log(bytes[0], bytes[99], new Uint8Array(new ArrayBuffer(2)).length);
