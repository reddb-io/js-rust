// @rust-only
// @no-engine
async function* events() {
  let index = 0
  try {
    while (index < 3) {
      index++
      try {
        if (index === 2) throw new Error("skip")
        yield index
      } catch {
        console.log("bad", index)
      }
    }
  } finally {
    console.log("closed")
  }
}
async function main() {
  for await (const n of events()) console.log("event", n)
  for await (const n of events()) {
    console.log("early", n)
    break
  }
}
main()
