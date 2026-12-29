// @rust-only
// @no-engine
function splitToRanges(min, max) {
  let stops = /* @__PURE__ */ new Set([max]);
  let stop = min + 1;
  while (min <= stop && stop <= max) {
    stops.add(stop);
    stop += 3;
  }
  stops = [...stops];
  stops.sort((a, b) => a - b);
  return stops;
}
const ranges = splitToRanges(1, 12);
console.log(ranges.length, ranges[0], ranges.join(","));
for (let i = 0; i < ranges.length; i++) console.log(ranges[i] * 2);

function tally(values) {
  let seen = new Map();
  for (const value of values) seen.set(value, (seen.get(value) || 0) + 1);
  seen = Array.from(seen);
  return JSON.stringify(seen);
}
console.log(tally(["a", "b", "a"]));

function unique(values) {
  let found = new Set(values);
  found.delete("skip");
  found = Array.from(found);
  return found.join("|") + " " + found.length;
}
console.log(unique(["x", "skip", "y", "x"]));

// The same shape inside a module wrapper, where the functions are nested.
function load(factory) {
  return factory();
}
console.log(load(function () {
  function collect(limit) {
    let found = new Set([limit]);
    found.add(1);
    found = [...found];
    return found;
  }
  function describe(limit) {
    let all = collect(limit);
    let text = "";
    for (let i = 0; i < all.length; i++) text += all[i] + ";";
    return text + all.length;
  }
  return describe(9) + " " + describe(1);
}));
