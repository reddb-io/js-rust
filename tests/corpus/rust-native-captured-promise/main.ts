// @rust-only
// @no-engine
import { noop } from './dep.js'
noop()
function cache() {
  let clearInProgress: Promise<void> | undefined
  const deletions = new Map<string, Promise<void>>()
  async function wait(key: string) {
    if (clearInProgress) await clearInProgress.catch(() => undefined)
    const pending = deletions.get(key)
    if (pending) await pending.catch(() => undefined)
    console.log(key)
  }
  function clear() {
    clearInProgress = Promise.resolve()
    deletions.set('set', Promise.reject('gone'))
  }
  return { wait, clear }
}
const c = cache()
async function main() {
  await c.wait('empty')
  c.clear()
  await c.wait('set')
}
main()
