// @rust-only
// @no-engine
class Box {
  get #count() { return 2; }
  #method() { return 3; }
  count() { return this.#count; }
  read() { return this.#method; }
  has(value: object) { return #method in value; }
}
const box = new Box();
const method = box.read();
console.log(box.count(), method());
console.log(box.has(box), box.has({}));

function factory() {
  return class Local {
    #method() { return 4; }
    read() { return this.#method(); }
  };
}
console.log(new (factory())().read());
