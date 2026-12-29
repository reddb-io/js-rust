function pass(flag) {
  if (flag) var size = 3;
  return describe(size, 1);
}
function describe(size, count) { return typeof size + count; }
console.log(pass(true), pass(false));
