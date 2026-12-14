// @rust-only
// @no-engine
function create(label: string) {
  return async function* read() {
    try {
      yield label
      throw new Error("stop")
    } catch {
      yield label + " recovered"
    }
    yield label + " end"
  }
}
async function main() {
  const iter = create("session")
  for await (const value of iter()) console.log(value)
}
main()
