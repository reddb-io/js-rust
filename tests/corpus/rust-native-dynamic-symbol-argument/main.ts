// @rust-only
// @no-engine
export {}
const read = Symbol('read')
class Resource {
  value = 42;
  [read]() { return this.value }
}
class Other extends Resource {
  [read]() { return this.value + 1 }
}
function notify(stream: any, value: Resource) {
  stream.emit('ready', value)
}

notify({ emit(name: string, x: any) { console.log(name, x[read]()) } }, new Other())
