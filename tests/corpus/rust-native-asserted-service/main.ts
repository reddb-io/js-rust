// @rust-only
// @no-engine
interface Service {
  id: string
  read(key: string): string
  clear(): void
}
function use(value: Service | undefined) {
  if (!value) return
  console.log(value.id, value.read('x'))
  value.id = 'new'
  value.clear()
}
function select(candidate: { read: unknown, clear: unknown }): Service | undefined {
  return candidate as Service
}
const original = {
  id: 'old',
  read(key: string) { return this.id + key },
  clear() { this.id += '!' }
}
use(select(original))
console.log(original.id)
use(undefined)
