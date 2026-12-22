// @rust-only
// @no-engine
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "js-rust-encodings-"));
const file = path.join(dir, "token");
fs.writeFileSync(file, "héllo token");
console.log(fs.readFileSync(file, { encoding: "ascii" }));
console.log(fs.readFileSync(file, { encoding: "latin1", flag: "r" }));
console.log(fs.readFileSync(file, "hex"));
console.log(fs.readFileSync(file, "base64"));
console.log(fs.readFileSync(file, "UTF-8"));
fs.rmSync(dir, { recursive: true });

const table = new Uint8Array(128);
function mark(characters) {
  for (const character of characters) table[character.charCodeAt(0)] = 1;
}
mark("a b\tc");
console.log(table[32], table[9], table[97], table[98], table[99], table[100]);
