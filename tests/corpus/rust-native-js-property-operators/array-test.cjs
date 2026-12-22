// @rust-only
// @no-engine
function same(a, b) { return a === b; }
function check(opts, needle) {
  if (!Array.isArray(opts.values)) return false;
  return opts.values.some(opts.compare.bind(null, needle));
}
console.log(check({ values: [1, 3], compare: same }, 3));
console.log(check({ values: [1, 3], compare: same }, 2));
function all(array, callback) { return array.every(callback); }
console.log(all([3, 3], same.bind(null, 3)));
try { all([], null); } catch (error) { console.log(error instanceof TypeError); }
function visit(opts) {
  if (Array.isArray(opts.values)) opts.values.forEach(opts.log.bind(null, "item"));
}
visit({ values: [2, , 4], log: (label, value, index) => console.log(label, value, index) });
function each(items, callback) { items.forEach(callback); }
try { each([], null); } catch (error) { console.log(error instanceof TypeError); }
function collect(chunks) {
  const strings = new Array();
  const others = Array();
  for (const chunk of chunks) {
    if (typeof chunk === "string") strings.push(chunk);
    else others.push(chunk);
  }
  return JSON.stringify([strings, others]);
}
console.log(collect(["a", 1, "b", 2]), collect([]));
let order = 0;
console.log(new Array(++order, ++order).join(","), JSON.stringify(Array("x", "y")), new Array(3).length);
