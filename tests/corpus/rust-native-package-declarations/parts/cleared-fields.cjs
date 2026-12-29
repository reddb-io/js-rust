class Cache {
  constructor() { this.last = 5; this.name = "n"; }
  clear() { this.last = null; this.name = undefined; return this; }
  view() { return { last: this.last, name: this.name }; }
}
const c = new Cache();
console.log(JSON.stringify(c.view())); c.clear(); console.log(JSON.stringify(c.view()), c.last, c.name);
