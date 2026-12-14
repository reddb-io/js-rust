// @rust-only
// @no-engine
function values(arg: readonly (number | string)[] | string): readonly unknown[] {
  if (typeof arg === "string" && arg.startsWith("@")) return []
  return arg as readonly unknown[]
}

function matches(arg: readonly (number | string)[] | string) {
  const list = values(arg)
  return list.some(item => item === 2)
}

console.log(matches([1, 2]), matches([1, "2"]), matches("@none"))
try {
  console.log(matches("str"))
} catch (err) {
  console.log(err instanceof TypeError)
}
