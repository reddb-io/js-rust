// @rust-only
// @no-engine
const util = require("./logical-lib.cjs");
function check(value) {
  const result = util.isObject(value);
  console.log(typeof result, result);
}
check(undefined);
check(null);
check(0);
check("");
check(false);
check("text");
check({});
