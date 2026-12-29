var options = { retries: 3, base: "/tmp" };
function reset() { options.retries = undefined; options.base = null; }
reset();
const { retries = 9, base } = options;
console.log(retries, base, `${options.base}`);
console.log(retries, base, `${options.base}`, 1);
