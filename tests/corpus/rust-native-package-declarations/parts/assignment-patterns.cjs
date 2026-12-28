// Loop heads that are variables, patterns and properties, and `var` patterns.
const log = (...values) => console.log(...values.map((value) => (typeof value === "string" ? value : JSON.stringify(value))));

let x;
for (x of [1, "two", null]);
log(x);
let key, value;
for ([key, value = "none"] of [["a", 1], ["b"]]) log(key, value);
for ({ key, value: { inner: value } = {} } of [{ key: 1, value: { inner: 2 } }, { key: 3 }]) log(key, value === undefined ? "undefined" : value);
const holder = { items: [] };
for (holder.current of ["p", "q"]) holder.items.push(holder.current);
for (holder.key in { m: 1, n: 2 }) holder.items.push(holder.key);
log(holder);
let index;
for (index in ["a", "b"]);
log(index, typeof index);
for (var hoisted of [1, 2]);
log(hoisted);
for (var [h1, h2 = h1] of [[1], [2, 3]]);
log(h1, h2);
for (var { p: h3 } of [{ p: "x" }]);
log(h3);
for (const { id, tags: [tag = "untagged"] = [] } of [{ id: 1, tags: ["t"] }, { id: 2 }]) log(id, tag);
const closures = [];
for (let [i, { n }] of [[0, { n: 1 }], [1, { n: 2 }]]) {
  closures.push(() => [i, n]);
  i += 10;
}
log(closures.map((read) => read()));

function hoist(flag) {
  if (flag) {
    var { left, right: [right] = [] } = { left: 1, right: [2] };
  }
  var [again, ...more] = [left, right, 3];
  return [left, right, again, more].map((item) => (item === undefined ? "undefined" : item));
}
log(hoist(true), hoist(false));

const map = new Map([["one", { n: 1 }], ["two", { n: 2 }]]);
for (const [name, { n }] of map) log(name, n);
let name2, entry;
for ([name2, entry] of map.entries()) if (entry.n === 1) break;
log(name2, entry);

async function main() {
  async function* pages() {
    yield { items: [1, 2], next: "a" };
    yield { items: [3] };
  }
  let page;
  for await (page of pages());
  log(page);
  for await (const { items: [head, ...tail], next = "end" } of pages()) log(head, tail, next);
  let item;
  for await ([item] of [Promise.resolve([5]), [6]]) log(item);
}
main();
