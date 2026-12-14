// @rust-only
// @no-engine
const client = require("./client.cjs")
const methods = { send: client.Client.prototype.send }
const instance = new client.Client()
console.log(typeof methods.send, methods.send === instance.send)
console.log(methods.send.call(instance, 3))
