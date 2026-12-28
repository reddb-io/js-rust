function o(flag) {
  if (flag) {
    var y = 1;
    var name = "n";
  }
  return { y, name };
}
console.log(JSON.stringify(o(true)), JSON.stringify(o(false)));
function last(list) {
  for (var i = 0; i < list.length; i++) var item = list[i];
  return item;
}
console.log(last(["a", "b"]), last([]));
function pass(flag) {
  if (flag) var size = 3;
  return describe(size, [size].length);
}
function describe(size, count) { return typeof size + count; }
console.log(pass(true), pass(false));
