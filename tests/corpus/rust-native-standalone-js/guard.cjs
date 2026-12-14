// @rust-only
// @no-engine
const helpers = require("./guard-lib.cjs");
console.log(helpers.keys(undefined).length, helpers.keys(null).length);
console.log(helpers.keys({ a: 1, b: 2 }).join(","));
