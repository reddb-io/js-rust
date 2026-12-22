// @rust-only
// @no-engine
async function applyAsync(fn, input) {
  return fn(await input);
}
function double(value) { return value * 2; }
function later(value) { return Promise.resolve(value + 1); }
async function run() {
  console.log(await applyAsync(double, Promise.resolve(3)));
  console.log(await applyAsync(later, Promise.resolve(6)));
}
run();
