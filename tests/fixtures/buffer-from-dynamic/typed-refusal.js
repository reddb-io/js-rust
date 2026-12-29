function copy(value) { return Buffer.from(value).toString('hex'); }
console.log(copy(new Uint32Array([0x12345678, 257, 4294967295])));
