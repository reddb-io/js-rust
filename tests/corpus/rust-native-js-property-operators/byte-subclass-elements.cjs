class Adapter extends Uint8Array {
  static wrap(buffer) {
    return new Adapter(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  }

  sum() {
    let total = 0;
    for (let i = 0; i < this.length; i++) total += this[i];
    return total;
  }

  fill0(value) {
    for (let i = 0; i < this.byteLength; i++) this[i] = value + i;
    return this;
  }
}
const buf = Buffer.from("hello");
const view = Adapter.wrap(buf.subarray(1, 4));
console.log(view.length, view.byteLength, view instanceof Adapter, view instanceof Uint8Array);
console.log(new Adapter(3).length, new Adapter([1, 2]).length, new Adapter().length, new Adapter(undefined).length);
class Own extends Uint8Array {
  constructor(size) {
    super(size * 2);
    this.kind = "own";
  }
}
const own = new Own(2);
console.log(own.length, own.kind);
console.log(view[0], view[1], view[3], view.sum());
view[0] = 74;
view[7] = 1;
console.log(buf.toString(), view[0], view[7], view.length);
view.fill0(65);
console.log(buf.toString());
let index = 1;
view[index] = 300;
console.log(view[index], view[index + 1], buf.toString().length);
view[0] += 1;
view[2]++;
console.log(view[0], view[2], view.sum());
