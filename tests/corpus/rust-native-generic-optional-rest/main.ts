// @rust-only
// @no-engine
function pick<T>(...values: Array<T | undefined>): T | undefined {
  for (const value of values) {
    if (value !== undefined) return value
  }
  return undefined
}
function mark<T>(n: number, value: T): T {
  console.log('mark', n)
  return value
}
const record = { text: 'one' }
const selected = pick(undefined, record)
if (selected) selected.text = 'two'
console.log(selected === record, record.text)
console.log(pick<number>(), pick(undefined, 0, 1), pick(false, true), pick('', 'later'))
console.log(pick(undefined, null), pick(undefined, 'value'))
console.log(pick(mark(1, undefined), mark(2, 'x'), mark(3, 'y')))
const sparse: Array<number | undefined> = []
sparse.length = 2
sparse[1] = 9
console.log(pick(...sparse))
