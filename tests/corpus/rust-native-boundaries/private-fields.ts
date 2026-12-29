// @rust-only
// @no-engine
class Box {
  #value = 1;
  get #current() { return this.#value; }
  read() { return this.#current; }
  update() {
    this.#value += 1;
    return this.#value++;
  }
  has(other: object) { return #value in other; }
}
const box = new Box();
console.log(box.read(), box.update(), box.read());
console.log(box.has(box), box.has({}));

function factory() {
  return class Local {
    #value = 4;
    read() { return this.#value; }
  };
}
console.log(new (factory())().read());
