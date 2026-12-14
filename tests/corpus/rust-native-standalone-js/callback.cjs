// @rust-only
// @no-engine
const fs = require("node:fs");
const util = require("node:util");
const read = (0, util.promisify)(fs.readFile);
console.log(typeof read);
read("message.txt", "utf8").then(value => console.log(value));
