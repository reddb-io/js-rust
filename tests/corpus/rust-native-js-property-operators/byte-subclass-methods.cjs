const encoder = new TextEncoder();
const NULL = new Uint8Array([0x6e, 0x75, 0x6c, 0x6c]);

class Adapter extends Uint8Array {
  string = null;
  static alloc(size) {
    const buffer = Buffer.alloc(size);
    return new Adapter(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  }
  toString() {
    return "text:" + this.length;
  }
  includes(search, position) {
    if (typeof search === "string") {
      return "string search";
    }
    return Uint8Array.prototype.includes.call(this, search, position);
  }
}

class Serializer {
  json;
  i = 0;
  constructor() {
    this.json = Adapter.alloc(8);
  }
  ensure(count) {
    const { i, json } = this;
    if (i + count > json.length) {
      const next = Adapter.alloc(json.length * 2 + count);
      next.set(this.json);
      this.json = next;
    }
  }
  write(text) {
    this.ensure(text.length);
    this.i += encoder.encodeInto(text, this.json.subarray(this.i)).written;
  }
  nothing() {
    this.ensure(NULL.length);
    this.json.set(NULL, this.i);
    this.i += NULL.length;
  }
  prefix(text) {
    this.ensure(text.length);
    this.json.copyWithin(1 + text.length, 1, this.i);
    encoder.encodeInto(text, this.json.subarray(1));
    this.i += text.length;
  }
  flush(raw) {
    const end = this.i;
    this.i = 0;
    if (end === 0) {
      return raw;
    }
    const result = this.json.subarray(0, end);
    this.json = Adapter.alloc(8);
    return result;
  }
}

const s = new Serializer();
s.write("{}");
s.nothing();
s.prefix("abc,");
const out = s.flush(undefined);
console.log(out.length, out instanceof Adapter, String(out), out.toString());
console.log(out.includes("x"), out.includes(123), Buffer.from(out).toString());
console.log(s.flush("raw"));

const view = Adapter.alloc(4);
console.log(view.byteLength, view.buffer.byteLength >= 4, view.byteOffset >= 0);
view.fill(7, 1).set([1], 0);
console.log(view[0], view[1], view[3], view.indexOf(7), view.at(-1), view.join("-"));
console.log(view.slice(1, 3).join(), view.subarray(2) instanceof Adapter, view.slice(2) instanceof Adapter);
const moved = view.copyWithin(2, 0, 2);
console.log(moved === view, view.join());
console.log(Buffer.from(view).toString("hex"), view.subarray(1).subarray(1).toString());
class Named extends Uint8Array {
  valueOf() {
    return "named";
  }
}
const erased = (value) => value;
console.log(Buffer.from(erased(new Named(2))).toString(), Buffer.from(erased(view)).toString("hex"));

class Destructured extends Uint8Array {}
class Holder {
  json = new Destructured(8);
  i = 6;
  ensure(count) {
    const { i, json } = this;
    console.log(i, json.length, i + count > json.length, this.json.length);
  }
}
new Holder().ensure(4);

const typed = new Uint8Array([5, 6, 7, 6]);
console.log(Uint8Array.prototype.includes.call(typed, 7), Uint8Array.prototype.indexOf.call(typed, 6));
console.log(Uint8Array.prototype.lastIndexOf.call(typed, 6, -2), Uint8Array.prototype.join.call(typed, "+"));
console.log(Uint8Array.prototype.slice.call(typed, 1, 3).join(), Uint8Array.prototype.at.call(typed, -1));
Uint8Array.prototype.set.call(typed, [9], 2);
console.log(Uint8Array.prototype.copyWithin.call(typed, 0, 2).join());
const borrowed = Uint8Array.prototype.lastIndexOf;
console.log(typeof borrowed, borrowed.call(typed, 9), erased(new Adapter(2)).includes(0));

class Label {
  toString() {
    return "label";
  }
}
class Money {
  valueOf() {
    return 42;
  }
}
for (const item of [new Label(), new Money()]) {
  console.log(String(item), +item > 1);
}
