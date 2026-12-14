// @rust-only
// @no-engine
const byTag = new Map<string, Set<string>>()
const live = new Set<string>()
live.add('one')
live.add('two')
byTag.set('key', live)
function remove(tag: string, item: string) {
  const keys = byTag.get(tag)
  keys?.delete(item)
  console.log(keys?.size, keys?.['size'])
  if (keys?.size === 0) byTag.delete(tag)
}
remove('key', 'two')
remove('key', 'one')
remove('key', 'one')
console.log(byTag.size, live.size)

let reads = 0
function getMap(present: boolean): Map<string, number> | null {
  reads++
  if (!present) return null
  const map = new Map<string, number>()
  map.set('ok', 1)
  return map
}
console.log(getMap(false)?.size, getMap(true)?.['size'], reads)
