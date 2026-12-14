const values = require("./tables.cjs");
const registry = require("./registry.cjs");
console.log(registry.lists.length, registry.lists[2] === values.single);
console.log(registry.lists[0][0], registry.lists[1] === values.limits, registry.lists[2][0] === values.single[0]);
values.strings.push("after");
console.log(registry.lists[3] === values.strings, registry.lists[3].length, registry.lists[3][2]);
