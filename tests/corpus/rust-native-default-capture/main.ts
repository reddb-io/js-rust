// @rust-only
// @no-engine
function pair(read: () => number): [number | undefined, () => number] {
  return [undefined, read]
}
function field(read: () => number): { value?: number, read: () => number } {
  return { read }
}
function run() {
  const [count = 10, read] = pair((): number => count)
  console.log(count, read())
  let { value = 20, read: get } = field((): number => value)
  console.log(value, get())
  value++
  console.log(value, get())
}
run()
