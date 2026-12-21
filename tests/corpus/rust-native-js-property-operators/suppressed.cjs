/// <reference lib="esnext.disposable" />
// @rust-only
// @no-engine
const e = new SuppressedError("new", "previous", "cleanup");
console.log(e.name, e.message, e.error, e.suppressed, e instanceof Error);
function make(a, b) {
  const E = typeof SuppressedError === "function" ? SuppressedError : Error;
  return new E(a, b, "failed");
}
const other = make("x", "y");
console.log(other.name, other.message, other.error, other.suppressed);
