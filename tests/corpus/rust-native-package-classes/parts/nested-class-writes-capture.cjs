function make() {
  let last;
  let next = 0;
  class Item {
    constructor(name) { last = name; }
    child() { class Child { constructor() { next += 5; this.at = next; } } return new Child().at; }
    each(list) { list.forEach((entry) => { last = entry; }); return last; }
  }
  return { Item, state: () => [last, next].join(" ") };
}
const { Item, state } = make();
const first = new Item("one");
console.log(first.child(), state());
console.log(first.each([1, 2, 3]), state());
