function hoist(flag) {
  if (flag) {
    var { left, right: [right] = [] } = { left: 1, right: [2] };
  }
  return JSON.stringify([left, right]);
}
console.log(hoist(true), hoist(false));
