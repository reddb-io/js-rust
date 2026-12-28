function Emitter() { this._events = {}; this._count = 0; }
Emitter.prototype.on = function on(name, fn) { (this._events[name] = this._events[name] || []).push(fn); this._count++; return this; };
Emitter.prototype.emit = function emit(name, value) { const list = this._events[name]; if (!list) return false; for (const fn of list) fn.call(this, value); return true; };
class Queue {
  constructor(limit) { Emitter.call(this); this.limit = limit; this.items = []; }
  add(item) { this.items.push(item); this.emit("add", item); return this; }
}
Object.setPrototypeOf(Queue.prototype, Emitter.prototype);
const q = new Queue(2);
q.on("add", (item) => console.log("added", item));
q.add("a").add("b");
console.log(q._count, q instanceof Queue, q instanceof Emitter);
const e = new Emitter(); e.on("x", (v) => console.log("x", v)); console.log(e.emit("x", 4), e._count, e instanceof Emitter);
