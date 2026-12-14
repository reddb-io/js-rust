// @rust-only
// @no-engine
import { BlockList, isIP } from 'node:net'
const cache = new Map<string, BlockList>()
function build(entries: string[]): BlockList {
  const key = entries.join('|')
  const cached = cache.get(key)
  if (cached) return cached
  const list = new BlockList()
  for (const entry of entries) {
    const slash = entry.indexOf('/')
    const addr = slash < 0 ? entry : entry.slice(0, slash)
    const family = isIP(addr) === 6 ? 'ipv6' : 'ipv4'
    if (slash < 0) list.addAddress(addr, family)
    else list.addSubnet(addr, Number.parseInt(entry.slice(slash + 1), 10), family)
  }
  cache.set(key, list)
  return list
}
const input = ['127.0.0.1', '::1', '10.0.0.0/8']
const list = build(input)
console.log(list === build(input), list.check('10.2.3.4'), build(input).check('::1', 'ipv6'))
console.log(build([]).check('127.0.0.1'), cache.size)
