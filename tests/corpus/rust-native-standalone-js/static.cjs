// @rust-only
// @no-engine
const lib = require("./factory.cjs");
const table = { create: lib.Factory.build, label: lib.Factory.label };
console.log(typeof table.create, table.create(6), table.label());
console.log(lib.Factory.build === table.create, Object.keys(lib.Factory).join(","));
