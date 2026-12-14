// @rust-only
// @no-engine
const client = require("./client.cjs")
function decorate(ctor, key) {
  const target = ctor.prototype
  const descriptor = Object.getOwnPropertyDescriptor(target, key)
  console.log(descriptor.writable, descriptor.enumerable, descriptor.configurable)
  const original = descriptor.value
  descriptor.value = function (n) { return original.call(this, n) + 10 }
  Object.defineProperty(target, key, descriptor)
  console.log(ctor.prototype === target)
}
const instance = new client.Client()
const old = client.Client.prototype.send
console.log(old.call(instance, 1))
decorate(client.Client, "send")
const updated = client.Client.prototype.send
console.log(old === updated, updated.call(instance, 1), updated === instance.send)
