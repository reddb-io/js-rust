var options = { retries: 3, base: "/tmp", nested: { on: true } };
function reset() { options.retries = undefined; options.base = null; options.nested = null; }
reset();
const { retries = 9, base } = options;
console.log(retries, base);
