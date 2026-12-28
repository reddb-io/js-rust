function use(decoder, bytes) { return decoder.decode(bytes) + "|" + decoder.encoding + "|" + decoder.fatal + "|" + decoder.ignoreBOM; }
const bytes = new Uint8Array([0xef, 0xbb, 0xbf, 104, 105]);
console.log(use(new TextDecoder(), bytes).length, use(new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }), bytes).length);
console.log(use(new TextDecoder("latin1"), new Uint8Array([0xe9])));
const { TextDecoder: Decoder, TextEncoder: Encoder } = require("util");
const text = new Decoder("utf-8");
const encoder = new Encoder();
console.log(use(text, encoder.encode("é€")), encoder.encoding, use(text, bytes.buffer), text.decode());
const { decode } = text;
try { decode(bytes); } catch (error) { console.log(error.name, error.code); }
try { use(text, "nope"); } catch (error) { console.log(error.name, error.code); }
const parts = [new Uint8Array([0xe2, 0x82]), new Uint8Array([0xac])];
let joined = "";
const holder = { decoder: new TextDecoder() };
for (const part of parts) joined += holder.decoder.decode(part, { stream: true });
joined += holder.decoder.decode();
console.log(joined, typeof holder.decoder.decode, holder.decoder instanceof TextDecoder);
