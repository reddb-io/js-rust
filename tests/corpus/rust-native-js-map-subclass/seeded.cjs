'use strict';
class Registry extends Map {
  constructor(entries) {
    super(entries);
  }
}
console.log(new Registry([['a', 1]]).get('a'));
const registry = new Registry([['x', 1], ['y', 2], ['x', 3]]);
console.log(registry.size, registry.get('x'), [...registry.keys()].join(','));
