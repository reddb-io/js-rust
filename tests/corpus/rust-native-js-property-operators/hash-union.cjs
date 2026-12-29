const { createHash } = require("node:crypto");
function start(secret) {
  return secret ? createHash("sha1") : createHash("sha256");
}
function either(flag, hash) {
  return flag ? hash : "none";
}
const a = start("");
const b = start("k");
let current = either(true, a);
console.log(current === a, current === b, a !== b);
current = either(true, b);
console.log(current === b, either(false, a));
console.log(a.update("x").digest("hex").slice(0, 8), b.update("x").digest("hex").slice(0, 8));
