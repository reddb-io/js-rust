// @rust-only
// @no-engine
function before(read: () => number): [number] {
  try {
    console.log(read())
  } catch (error) {
    console.log(error instanceof ReferenceError)
  }
  return [42]
}
function run() {
  const [answer] = before((): number => answer)
  console.log(answer)
}
run()
