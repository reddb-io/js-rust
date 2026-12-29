var { Readable: Readable9 } = require("stream");
const test = (kind) => kind instanceof Readable9;
console.log(test("a"), test({}));
