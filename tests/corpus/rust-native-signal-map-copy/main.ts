// @rust-only
// @no-engine
import { createSignal } from "./signal.js"
type Info = { name: string }
const [domains, setDomains] = createSignal<Map<string, Info>>(new Map())
function add(key: string) {
  const updated = new Map(domains())
  updated.set(key, { name: key })
  setDomains(updated)
}
add("one")
add("two")
setDomains((prev: Map<string, Info>) => {
  const updated = new Map(prev)
  updated.set("three", { name: "third" })
  return updated
})
console.log(domains().size, domains().get("two")?.name)
