class Zero extends Array { constructor(size) { super(size); this.fill(0); } sum() { return this.reduce((a, b) => a + b, 0); } }
class Pick { constructor(flag) { if (flag) return [1, 2]; this.kind = "own"; } }
const kinds = { Zero, Pick };
console.log(Zero.name, Object.getPrototypeOf(Zero) === Array, Object.getPrototypeOf(Zero.prototype) === Array.prototype, typeof Zero.prototype.sum);
const make = (name, ...args) => new kinds[name](...args);
console.log(Array.isArray(make("Pick", true)), make("Pick", false).kind);
const Chosen = kinds.Pick;
console.log(new Chosen(1).length, new Chosen(0).kind, [] instanceof Zero);
