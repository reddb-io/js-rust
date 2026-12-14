// @rust-only
// @no-engine
export {}
const state = Symbol("state")
const read = Symbol("read")
class Parent {
  [state] = 3
  get value() { return this[state] }
  [read]() { return this[state] + 1 }
}
class Left extends Parent {
  [read]() { return this[state] + 2 }
}
class Right extends Parent {
  [read]() { return this[state] + 3 }
}
function show(value: Parent) {
  const dynamic: any = value
  console.log(value.value, dynamic[read]())
}
show(new Left())
show(new Right())
show(new Parent())
