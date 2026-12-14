// @rust-only
// @no-engine
"use strict";
require("./bootstrap.cjs");
function unpack(definition) {
  let output = [];
  output = output.concat(definition.items);
  return output;
}
console.log(unpack({ items: ["a", "b"] }).join("|"), unpack({ items: 4 })[0]);
class Bag {
  constructor() {
    const self = this;
    self.read = () => self.value;
    self.value = 12;
  }
}
const bag = new Bag();
console.log("constructed", bag instanceof Bag, Object.keys(bag).sort().join(","));
console.log(typeof bag.read);
console.log(bag.read());
