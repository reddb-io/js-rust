// @rust-only
// @no-engine
import { invoke, inspect } from './helper.ts'
class Counter {
  count = 1
  label = 'item'
  read() { return this.label + this.count }
  apply() { return invoke(this) }
  inspect() { return inspect(this, ['prefix']) }
}
const counter = new Counter()
console.log(counter.apply(), counter.count, counter.inspect())
const simple = { count: 7, read() { return 'plain' + this.count } }
console.log(invoke(simple), simple.count)
