// @rust-only
// @no-engine
import { EventEmitter } from 'node:events'
const tag = Symbol('tag')
class Tagged extends Error {
  [tag]() { return 'tagged' }
}
function notify(bus: EventEmitter, error: Error) {
  bus.emit('issue', error)
}
const bus = new EventEmitter()
bus.on('issue', (err: any) => console.log(err[tag]()))
notify(bus, new Tagged())
async function readVersion() {
  const pkg = await import('./data.json', { with: { type: 'json' } }) as { default: { version: string } }
  const again = await import('./data.json', { with: { type: 'json' } })
  console.log(pkg.default?.version, pkg.default === again.default)
}
readVersion()
