// @rust-only
// @no-engine
function sources() {
  console.log('sources')
  return [{ a: 1, b: 2 }, { a: 3, b: 4 }]
}
function last() {
  console.log('last')
  return { b: 5 }
}
const result = Object.assign({}, ...sources(), last())
console.log(result.a, result.b, Object.keys(result).join(','))
const empty: Record<string, string>[] = []
console.log(Object.keys(Object.assign({}, ...empty)).length)
const providers = [{ data: { name: 'one' } }, { data: { name: 'two' } }]
const merged = Object.assign({}, ...providers.map(value => value.data))
console.log(merged.name)
