// @rust-only
// @no-engine
console.log(process.sourceMapsEnabled);
process.setSourceMapsEnabled(true);
console.log(process.sourceMapsEnabled);
process.setSourceMapsEnabled(false);
console.log(process.sourceMapsEnabled);
const {stripVTControlCharacters} = require("node:util");
console.log(stripVTControlCharacters("\x1b[31mred\x1b[0m"));
