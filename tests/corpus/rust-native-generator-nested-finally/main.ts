// @rust-only
// @no-engine
async function* stream(fail: boolean) {
  try {
    yield 1
    if (fail) throw new Error("body")
    yield 2
  } finally {
    try {
      await Promise.resolve(0)
      console.log("cleanup")
    } finally {
      if (fail) console.log("failed")
      console.log("finished")
    }
  }
}

async function main() {
  for await (const n of stream(false)) {
    console.log("early", n)
    break
  }
  try {
    for await (const n of stream(true)) console.log("before", n)
  } catch {
    console.log("caught")
  }
  for await (const n of stream(false)) console.log("normal", n)
}
main()
