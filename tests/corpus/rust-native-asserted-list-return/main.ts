// @rust-only
// @no-engine
type Literal = string | number | boolean | null

function select(arg: readonly Literal[] | string): readonly unknown[] {
  if (typeof arg === 'string' && arg.startsWith('@')) {
    return [arg.slice(1)]
  }
  return arg as readonly unknown[]
}

const items: Literal[] = [1, true]
const a: unknown = select(items)
items.push(null)
console.log(a === items, JSON.stringify(a))
console.log(JSON.stringify(select('@field')))
const b: unknown = select('text')
console.log(typeof b, b === 'text', Array.isArray(b))
