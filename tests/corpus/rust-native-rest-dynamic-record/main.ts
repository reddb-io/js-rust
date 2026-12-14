// @rust-only
// @no-engine
const shared = { value: 11, nested: { value: 11 } }
function invoke(listener: (...args: any[]) => void) {
  listener(shared)
}
function mutate(value: any) {
  value.value++
}

invoke((a) => { a.value++ })
console.log(shared.value, shared.nested.value)
invoke((a) => { const b = a; const c = b; c.value = 12 })
console.log(shared.value, shared.nested.value)
invoke((a) => { const b = a.nested; b.value++ })
console.log(shared.value, shared.nested.value)
invoke((a) => { const box = [a]; const b = box[0]; b.value++ })
console.log(shared.value, shared.nested.value)
invoke((a) => { mutate(a) })
console.log(shared.value, shared.nested.value)
invoke((a) => { const box = { item: a }; const b = box.item; b.value++ })
console.log(shared.value, shared.nested.value)
