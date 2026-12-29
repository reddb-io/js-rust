function h(flag) {
  if (flag) {
    var y = 1;
    var name = "n";
  }
  return [y, 2];
}
console.log(JSON.stringify(h(true)), JSON.stringify(h(false)));
