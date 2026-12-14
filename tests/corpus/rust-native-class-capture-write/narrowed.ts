// @rust-only
// @no-engine
let current: ((n: number) => number) | undefined
function first(n: number) { return n + 1 }
function second(n: number) { return n + 2 }
current = first
const Reader = class {
  read() { return current!(3) }
  update() { current = second }
}
const value = new Reader()
console.log(value.read())
value.update()
console.log(value.read(), current(3))
