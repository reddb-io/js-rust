const parts = ["a"];
const add = (value) => { parts.push(value); };
add("b"); add(3); add(["c", ["d"]]); add(null);
parts[1] = 5;
console.log(JSON.stringify(parts), parts.length, typeof parts[1], parts[0].toUpperCase());
class Doc {
  constructor() { this.items = ["x"]; this.names = ["n"]; }
  put(value) { this.items.push(value); this.names.push("m"); return this; }
}
const doc = new Doc().put(7).put({ a: 1 });
console.log(JSON.stringify(doc.items), doc.names.join(), doc.items.length);
let maybe = [1, 2];
function reset() { maybe = null; }
maybe.push("three");
console.log(maybe.length, maybe[2]);
reset();
console.log(maybe);
const nums = [1, 2, 3];
nums.push(4); nums.unshift(0); nums[5] = 9;
let sum = 0;
for (const n of nums) sum += n;
console.log(sum, nums.join());
const mixed = [1];
mixed.push(...["a", "b"], ...new Set([true]));
console.log(JSON.stringify(mixed));
