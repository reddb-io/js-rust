function make(limit) {
  let next = 0;
  let last;
  let names = [];
  class Item {
    id = next++;
    constructor(name) { last = name; names = names.concat(name); limit -= 1; }
    get left() { limit--; return limit; }
    set left(value) { limit = value; }
    static reset() { next = 100; names = []; return next; }
    static total() { return names.length + ":" + next; }
    child() {
      class Child { constructor() { next += 5; this.at = next; } peek() { return next; } }
      const child = new Child();
      next++;
      return child.at + "/" + child.peek() + "/" + next;
    }
    async drain() { for (let i = 0; i < 3; i++) { next += i; await null; } return next; }
    *walk() { while (next < 110) { next += 2; yield next; } }
    each(list) { list.forEach((entry) => { last = entry; next += entry; }); return last; }
    guarded() { try { next = -1; throw new Error("stop"); } catch { next = 50; } finally { next++; } return next; }
    pick(kind) { switch (kind) { case "a": next = 1; break; default: next = 2; } return next; }
    swap(value) { return (last = value) + "!" + last; }
  }
  return { Item, state: () => [next, last, names.join("+"), limit].join(" ") };
}
const { Item, state } = make(10);
const first = new Item("one");
const second = new Item("two");
console.log(first.id, second.id, state());
console.log(first.left, state());
first.left = 40;
console.log(state());
console.log(Item.total(), Item.reset(), Item.total(), state());
console.log(first.child(), state());
console.log([...first.walk()].join(), state());
console.log(first.each([1, 2, 3]), state());
console.log(first.guarded(), state());
console.log(first.pick("a"), state(), first.pick("b"), state());
console.log(first.swap("z"), state());
const pending = first.drain();
new Item("three");
pending.then((value) => console.log(value, state()));
