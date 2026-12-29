var warned = new Set();
var emitWarning = (...a) => {
  typeof process === "object" && process && typeof process.emitWarning === "function" ? process.emitWarning(...a) : console.error(...a);
};
var warn = (code, what, instead, fn) => {
  warned.add(code);
  emitWarning(`The ${what} is deprecated. Please use ${instead} instead.`, "DeprecationWarning", code, fn);
};
if (process.argv.length > 5) warn("X", "option", "other", warn);
console.log(warned.size);
