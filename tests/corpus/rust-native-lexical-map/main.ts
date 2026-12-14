// @rust-only
// @no-engine
let value!: Map<string, number>
console.log(value)
value = new Map<string, number>()
value.set('key', 7)
console.log(value.get('key'))
function inspect(value: Map<string, number> | null | undefined) {
  console.log(value)
}
inspect(undefined)
inspect(null)
