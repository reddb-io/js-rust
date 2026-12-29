const values = Object.freeze([1, 2]);
console.log(Object.isFrozen(values), values.length);
try {
  values[0] = 9;
} catch (error) {
  console.log(error instanceof TypeError);
}
console.log(values[0]);
