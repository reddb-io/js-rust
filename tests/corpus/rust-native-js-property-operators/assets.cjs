// @rust-only
// @no-engine
const path = require("node:path");
function load(dir) { return require(path.join(dir, "asset.json")); }
const a = load(__dirname);
const b = load(__dirname);
console.log(a.active, a.value, a === b);
