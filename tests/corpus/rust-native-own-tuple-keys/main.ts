// @rust-only
// @no-engine
function list(source: [number, string]) {
  for (const key in source) {
    if (Object.prototype.hasOwnProperty.call(source, key)) console.log(key)
  }
}
list([7, "ok"])
function inspect(source: [number, string]) {
  console.log(Object.prototype.hasOwnProperty.call(source, "length"))
  console.log(Object.prototype.hasOwnProperty.call(source, "2"))
}
inspect([1, "a"])
