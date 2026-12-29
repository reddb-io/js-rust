function make() {
  let next = 1;
  class Item {
    static total() { return next; }
    static add(n) { next += n; return Item.total(); }
    static twice(n) { return this.add(n) + this.add(n); }
  }
  return Item;
}
const Item = make();
console.log(Item.total(), Item.add(4), Item.twice(2), Item.total());
function local() {
  let count = 5;
  class Box { static get() { return count; } static put(v) { count = v; } }
  console.log(Box.get());
  Box.put(8);
  console.log(Box.get(), count);
}
local();
