function writeKey(obj) {
  Object.defineProperty(obj, "__proto__", { value: undefined, writable: true, enumerable: true, configurable: true });
}

class Union {
  constructor() {
    this.to = { count: 0 };
  }
  run(key) {
    if (key === "__proto__") writeKey(this.to);
    this.to[key] = "v";
    this.to.count++;
    return this.to;
  }
}

const union = new Union();
const out = union.run("__proto__");
console.log(Object.keys(out).join(","), out.count, Object.getPrototypeOf(out) === Object.prototype);
const plain = { a: 1 };
writeKey(plain);
const key = "__proto__";
plain[key] = 5;
console.log(Object.keys(plain).join(","), plain.a, Object.getPrototypeOf(plain) === Object.prototype, JSON.stringify(plain));
