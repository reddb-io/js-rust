// @rust-only
// @no-engine
async function* input() {
  yield 1
  yield 2
  yield 3
  yield 4
}

async function* filter(items: AsyncIterable<number>) {
  for await (const n of items) {
    if (n === 1) {
      yield n
      continue
    }
    if (n === 2) continue
    yield n
    break
  }
  let i = 0
  try {
    while (i < 4) {
      i++
      try {
        try {
          yield i
          if (i === 1) continue
          if (i === 2) break
        } catch {
          console.log("unexpected inner handler")
        }
      } catch {
        console.log("unexpected middle handler")
      }
    }
    throw new Error("after loop")
  } catch {
    console.log("outer handler", i)
  }
}

async function main() {
  for await (const n of filter(input())) console.log("item", n)
}
main()
