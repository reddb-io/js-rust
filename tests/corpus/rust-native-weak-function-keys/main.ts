// @rust-only
// @no-engine
type Key = (n: number) => number;

function make(delta: number): Key {
  return (n) => n + delta;
}

const first = make(1);
const alias = first;
const second = make(1);
const selected = new WeakSet<Key>();
const labels = new WeakMap<Key, string>();
selected.add(first);
labels.set(first, "first");
console.log(selected.has(alias), selected.has(second), labels.get(alias), labels.has(second));
console.log(selected.delete(alias), selected.has(first), labels.get(first));
console.log(labels.delete(alias), labels.has(first));
const seed = new WeakSet<Key>([first, first, second]);
console.log(seed.has(alias), seed.has(second), seed.has(make(1)));

const set = new WeakSet<object>();
const map = new WeakMap<object, number>();
const key = () => 1;
set.add(key);
map.set(key, 1);
console.log(set.has(key), set.has(() => 1), map.get(key), map.has(() => 1));

const value: unknown = new WeakMap<object, number>();
const owner: unknown = { map: new WeakMap<object, number>() };
const erased: any = value;
const nested: any = owner;
erased.set(key, 4);
nested.map.set(key, 8);
console.log(erased.has(key), erased.get(key), nested.map.get(key), erased.delete(key), nested.map.has(key));
