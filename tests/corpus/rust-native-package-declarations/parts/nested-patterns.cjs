// Destructuring of every shape, over every kind of source.
const log = (...values) => console.log(...values.map((value) => (typeof value === "string" ? value : JSON.stringify(value))));

function nested({ a: { b: [first, second = "two"] = [], ...others } = {}, c = first } = {}) {
  return [first, second, others, c].map((value) => (value === undefined ? "undefined" : value));
}
log(nested(), nested({}), nested({ a: { b: [1, 2], d: 4 } }), nested({ a: { b: [1], e: 5 }, c: 6 }));

const arrow = ([x, [y = x] = [], ...rest] = [1], { z = x + y } = {}) => [x, y, rest, z];
log(arrow(), arrow([2, [3], 4, 5]), arrow([2, []], { z: 9 }));

class Point {
  constructor([x, y = 0] = [], { label: { text = "none" } = {} } = {}) {
    this.x = x;
    this.y = y;
    this.text = text;
  }
  move([dx, dy = dx]) {
    this.x += dx;
    this.y += dy;
    return this;
  }
}
const point = new Point([1], { label: { text: "p" } }).move([4]);
log(point.x, point.y, point.text, new Point().text);

const [s1, ...srest] = new Set(["a", "b", "c"]);
log(s1, srest);
const [[k1, v1], ...entries] = new Map([["k", 1], ["l", 2], ["m", 3]]);
log(k1, v1, entries);
function* numbers() {
  try {
    yield 1;
    yield 2;
    yield 3;
  } finally {
    console.log("closed");
  }
}
const [n1, n2] = numbers();
log(n1, n2);
const [m1, ...mrest] = numbers();
log(m1, mrest);
const [c1, , c3 = "?", c4 = "!"] = "xyz";
log(c1, c3, c4);
const { length, [length - 1]: last } = "héllo";
log(length, last);

try {
  throw Object.assign(new Error("boom"), { code: "E_BOOM", info: { path: "/p" } });
} catch ({ message, code, info: { path } }) {
  log(message, code, path);
}
try {
  JSON.parse("{");
} catch ({ name }) {
  log(name);
}

const target = { list: [] };
let swapA = 1, swapB = "b";
[swapA, swapB] = [swapB, swapA];
log(swapA, swapB);
[target.first, target.list[0], ...target.rest] = [1, 2, 3, 4];
log(target);
let a, b, others;
({ a, b: [b] = ["default"], ...others } = { a: 1, c: 3, d: 4 });
log(a, b, others);
({ a = 10, b: { deep: a = 11 } = {} } = { b: { deep: undefined } });
log(a);
const source = { a: 7 };
const result = ({ a } = source);
log(result === source, a);

const order = [];
const track = (name, value) => (order.push(name), value);
const { [track("k1", "p")]: o1 = track("d1", 1), [track("k2", "q")]: o2 = track("d2", 2) } = { p: 5 };
log(order, o1, o2);

for (const value of [undefined, null]) {
  try {
    const { x } = value;
    log("unreachable", x);
  } catch (error) {
    log(error instanceof TypeError);
  }
  try {
    const [x] = value;
    log("unreachable", x);
  } catch (error) {
    log(error instanceof TypeError);
  }
}
