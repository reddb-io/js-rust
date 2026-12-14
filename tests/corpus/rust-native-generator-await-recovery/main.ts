// @rust-only
// @no-engine
async function* recover() {
  let value = 0
  try {
    value = await Promise.reject(new Error("missing"))
    yield value
  } catch {
    value = await Promise.resolve(7)
    yield value
  }
  yield value + 1
}
async function main() {
  for await (const n of recover()) console.log("item", n)
}
main()
