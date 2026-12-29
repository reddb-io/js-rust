const { createHash } = require("node:crypto");
const data = JSON.parse('{"text":"abc"}');
const bytes = (value) => Buffer.from(value, "utf8");
const pick = (flag) => flag ? data.text : bytes(data.text);
console.log(createHash("sha256").update(pick(true)).digest("hex") === createHash("sha256").update(pick(false)).digest("hex"));
console.log(createHash("md5").update(pick(true)).update("x").update(pick(false)).digest("base64"));
const hash = createHash("sha1"); hash.update(pick(false)); hash.update(pick(true)); console.log(hash.digest("hex"));
console.log(createHash("sha256").update(bytes("abc")).digest("base64url"), createHash("sha256").update("abc").digest("hex"));
