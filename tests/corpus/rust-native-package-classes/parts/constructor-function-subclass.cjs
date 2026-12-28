function Emitter() { this._events = {}; this._count = 0; }
Emitter.prototype.on = function on(name, fn) { (this._events[name] = this._events[name] || []).push(fn); this._count++; return this; };
Emitter.prototype.emit = function emit(name, value) { const list = this._events[name]; if (!list) return false; for (const fn of list) fn.call(this, value); return true; };
Emitter.prototype.addListener = Emitter.prototype.on;
class Queue extends Emitter {
  constructor(limit) { super(); this.limit = limit; this.items = []; }
  add(item) { this.items.push(item); this.emit("add", item); if (this.items.length === this.limit) this.emit("full", this.items.length); return this; }
  get size() { return this.items.length; }
}
const q = new Queue(2);
q.on("add", (item) => console.log("added", item)).addListener("full", function (n) { console.log("full", n, this === q); });
q.add("a").add("b");
console.log(q.size, q._count, q instanceof Queue, q instanceof Emitter, q.emit("none"), Object.getPrototypeOf(Queue.prototype) === Emitter.prototype);
