function hoist(flag) {
  if (flag) {
    var left = 1, right = 2;
  }
  var [again, ...more] = [left, right, 3];
  return [left, right, again, more].map((item) => (item === undefined ? "undefined" : item));
}
console.log(JSON.stringify([hoist(true), hoist(false)]));
