// @rust-only
// @no-engine
const token = Symbol('key')
const item = { visible: undefined, 0: true, [token]: 1 }
function target() {
  console.log('target')
  return item
}
function key() {
  console.log('key')
  return 'visible'
}
console.log(Reflect.has(target(), key()))
console.log(Reflect.has(item, 0), Reflect.has(item, token))
console.log(Reflect.has(item, 'toString'), Reflect.has(item, 'missing'))
const proxy = new Proxy(item, {
  has(object, property) {
    return property === 'virtual' || Reflect.has(object, property)
  }
})
console.log(Reflect.has(proxy, 'virtual'), Reflect.has(proxy, 'visible'), Reflect.has(proxy, 'no'))
console.log(Reflect.has(new Proxy(item, {}), token))
const hidden = new Proxy(item, { has() { return false } })
console.log(Reflect.has(hidden, 'visible'))
Object.defineProperty(item, 'locked', { value: 1, configurable: false })
try {
  console.log(Reflect.has(hidden, 'locked'))
} catch (error) {
  console.log(error instanceof TypeError)
}
try {
  Reflect.has(null as any, 'x')
} catch (error) {
  console.log(error instanceof TypeError)
}
