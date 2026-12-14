// @rust-only
// @no-engine
type Fields = { _source?: string, _index?: number }
function keyFor(raw: Fields): string {
  const name = raw._source ?? 'inline'
  const index = raw._index ?? 0
  return `${name}:${index}`
}
function increment(raw: Fields) {
  raw._index = (raw._index ?? 0) + 1
}
function consume(raw: Record<string, unknown> & Fields) {
  console.log(keyFor(raw), raw._index, raw['extra'])
  increment(raw)
  console.log(keyFor(raw), raw['extra'])
}
function add(rawPolicy: unknown) {
  if (rawPolicy === null || typeof rawPolicy !== 'object') return
  consume(rawPolicy as Record<string, unknown> & Fields)
}
const policy = { _source: 'local', _index: 7, extra: 'kept' }
add(policy)
console.log(policy._index)
add({extra: 'default'})
