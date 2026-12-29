var options = { retries: 3, base: "/tmp", nested: { on: true } };
function reset() { options.retries = undefined; options.base = null; options.nested = null; }
const saved = { ...options };
reset();
console.log(JSON.stringify(options), JSON.stringify(saved), Object.keys(options).join());
const { retries = 9, base } = options;
console.log(retries, base, `${options.base}`, options.nested?.on);
