function use(decoder, bytes) { return decoder.decode(bytes); }
const text = new TextDecoder("utf-8");
const bytes = new Uint8Array([104, 105]);
console.log(use(text, bytes), use(text, bytes.buffer));
try { use(text, "nope"); } catch (error) { console.log(error.name, error.code); }
