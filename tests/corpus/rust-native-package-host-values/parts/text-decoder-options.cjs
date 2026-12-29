var decoder = new TextDecoder("utf-8", { ignoreBOM: true, fatal: true });
console.log(JSON.stringify(decoder.decode()));
function text(bytes) { return decoder.decode(bytes.subarray(0, bytes.length)); }
console.log(text(new Uint8Array([104, 105])), text(new Uint8Array([0xef, 0xbb, 0xbf, 65])).length);
try { text(new Uint8Array([0xff])); } catch (error) { console.log(error.name, error.code, error.message, error instanceof TypeError); }
const plain = new TextDecoder();
console.log(plain.decode(new Uint8Array([0xef, 0xbb, 0xbf, 65])).length, plain.fatal, plain.ignoreBOM, plain.encoding, decoder.fatal, decoder.ignoreBOM);
console.log(new TextDecoder("utf8", { ignoreBOM: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf, 0xff])).length);
console.log(new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf, 66])));
const cut = new TextDecoder("utf-8", { fatal: true });
try { cut.decode(new Uint8Array([65, 0xe2, 0x82])); } catch (error) { console.log(error.code); }
console.log(cut.decode(new Uint8Array([0xe2, 0x82]), { stream: true }) + cut.decode(new Uint8Array([0xac])));
console.log(new TextDecoder("latin1").encoding, new TextDecoder("utf-16le").encoding, new TextDecoder("UTF8").encoding);
