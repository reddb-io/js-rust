// @rust-only
// @no-engine
import { emitKeypressEvents } from "node:readline"
type Key = { name?: string, ctrl: boolean, meta: boolean, shift: boolean }
function onKey(text: string | undefined, key: Key) {
  console.log(text === undefined, key.name, key.ctrl, key.meta, key.shift)
  if (key.name === "escape") process.stdin.off("keypress", onKey)
}
emitKeypressEvents(process.stdin)
emitKeypressEvents(process.stdin)
process.stdin.on("keypress", onKey)
process.stdin.on("keypress", onKey)
process.stdin.off("keypress", onKey)
console.log("ready")
