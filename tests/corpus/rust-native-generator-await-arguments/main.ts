// @rust-only
// @no-engine
function mark(n: number) {
  console.log("mark", n)
  return n
}
function collect(a: number, b: number, c: number) {
  console.log("args", a, b, c)
}
async function* run() {
  collect(mark(1), await Promise.resolve(mark(2)), mark(3))
  yield await Promise.resolve(4)
  collect(await Promise.resolve(mark(5)), mark(6), await Promise.resolve(mark(7)))
}
async function main() {
  for await (const n of run()) console.log("item", n)
}
main()
