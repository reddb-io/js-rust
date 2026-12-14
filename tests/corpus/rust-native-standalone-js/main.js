// @rust-only
// @no-engine
function first(...values) {
  return values[0];
}
function total(items) {
  return items.filter(x => x >= 10).reduce((sum, x) => sum + x, 0);
}
console.log(first(12, 8), total([12, 8, 20, 3]));
