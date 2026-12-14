// @rust-only
// @no-engine
async function* steps(): AsyncGenerator<number, number, unknown> {
  let value = 0
  for (let i = 1; i <= 3; i++) {
    value = await Promise.resolve(value + i)
    console.log("step", value)
    yield value
  }
  return await Promise.resolve(value + 10)
}
async function main() {
  const iter = steps()
  console.log(JSON.stringify(await iter.next()))
  console.log(JSON.stringify(await iter.next()))
  console.log(JSON.stringify(await iter.next()))
  console.log(JSON.stringify(await iter.next()))
}
main()
