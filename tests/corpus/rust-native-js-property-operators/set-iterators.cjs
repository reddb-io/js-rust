function pick(schema, value) {
  const keys = new Set(Object.keys(schema));
  for (const key in value) {
    keys.delete(key);
  }
  if (keys.size === 1) {
    const k = keys.values().next().value;
    return [k, typeof k];
  }
  const rest = [];
  for (const k of keys.keys()) rest.push(k);
  const it = keys.values();
  const first = it.next();
  return [rest.join(","), first.done, first.value, [...keys.values()].length];
}
console.log(pick({ a: 1, b: 2 }, { a: 3 }).join(" "));
console.log(pick({ a: 1, b: 2, c: 3 }, {}).join(" "));
const set = new Set([5, 6]);
const entry = set.entries().next().value;
console.log(entry[0], entry[1], set.values().next().value + 1);
