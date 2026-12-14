// @rust-only
// @no-engine
const Base = require("./cycle-base.cjs");
console.log(Base.inherited.marker, Base.prototype.constructor === Base);
function inspect(value) {
  return typeof value.prototype;
}
console.log(inspect(Base), inspect(() => 1), inspect(async function () {}));
