function pick(value) { return value; }
function f(input) {
  const seen = [], other = [], none = [];
  for (const value of new Set([1, 2])) seen.push(value);
  seen.push("a" + 1);
  other.push(pick(input));
  other.push("x");
  none.push(undefined);
  none.push(null);
  none.push("z");
  console.log(JSON.stringify(seen), JSON.stringify(other), JSON.stringify(none));
}
f({ a: 1 });
f(3);
