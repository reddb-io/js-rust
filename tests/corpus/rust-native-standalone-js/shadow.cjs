// @rust-only
// @no-engine
const load = require("./local-fetch.cjs");
console.log(load("file"), load.local("asset"), load === globalThis.fetch);
