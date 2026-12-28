function makeLoader() {
  function configure(args = [], cwd = process.cwd(), load = require) {
    return { load };
  }
  return configure;
}
const factory = makeLoader();
function forward(fn) {
  const explicit = fn([], undefined, require);
  const omitted = fn();
  console.log(typeof explicit.load, explicit.load === require, omitted.load === require);
}
forward(factory);
