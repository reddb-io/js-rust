// @rust-only
// @no-engine
async function* source() {
  try {
    yield 1
    yield 2
  } finally {
    console.log("closed")
    throw new Error("close")
  }
}
async function* mapped() {
  for await (const value of source()) {
    if (value === 2) throw new Error("body")
    yield value + 10
  }
}
async function main() {
  try {
    for await (const item of mapped()) console.log("item", item)
  } catch (error) {
    console.log("caught", (error as Error).message)
  }
}
main()
