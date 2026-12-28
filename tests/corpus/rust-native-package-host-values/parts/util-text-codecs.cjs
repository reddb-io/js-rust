const { TextDecoder: Decoder, TextEncoder: Encoder } = require("util");
const encoder = new Encoder();
console.log(encoder.encode("é").length, encoder.encoding);
const text = new Decoder("utf-8");
console.log(text.decode(encoder.encode("é€")), text.decode());
