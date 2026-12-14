// @rust-only
// @no-engine
import { AsyncLocalStorage } from 'node:async_hooks'
function contexts() {
  const active = new AsyncLocalStorage<string | undefined>()
  const secondary = new AsyncLocalStorage<number | undefined>()
  function read() {
    console.log(active.getStore(), secondary.getStore())
  }
  function set(value: string) {
    active.enterWith(value)
  }
  function enter(value: string) {
    active.run(value, () => {
      read()
      secondary.run(7, read)
      read()
    })
  }
  return { enter, read, set }
}
const a = contexts()
a.read()
a.set('outer')
a.read()
a.enter('request')
a.read()
