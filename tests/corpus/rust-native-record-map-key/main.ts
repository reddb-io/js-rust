// @rust-only
// @no-engine
interface Layer {
  id: string
  active(): boolean
}
type Health = { failures: number, openUntil: number }
const readHealth = new Map<Layer, Health>()
function state(layer: Layer): Health {
  const health = readHealth.get(layer) ?? { failures: 0, openUntil: 0 }
  readHealth.set(layer, health)
  return health
}
const first: Layer = { id: 'a', active() { return true } }
const other: Layer = { id: 'a', active() { return true } }
const alias = first
state(first).failures++
first.id = 'b'
console.log(state(alias).failures, state(other).failures, readHealth.size)
const readonlyView: ReadonlyMap<Layer, Health> = readHealth
console.log(readonlyView.get(alias) === state(first), readHealth.has(other))
console.log(readHealth.delete(alias), readHealth.has(first), readHealth.size)
