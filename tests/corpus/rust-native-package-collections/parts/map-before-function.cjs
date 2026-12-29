function run() {
  var table = new Map([["a", 1], ["b", 2]]);
  var early = () => typeof late;
  console.log(early(), table.size, table.get("a"), table.has("z"));
  var late = new Map([["x", "y"]]);
  console.log(early(), late.get("x"));
  table.set("c", 3);
  for (const [key, value] of table) console.log(key, value);
  table.forEach((value, key) => console.log(value, key));
  console.log([...table.keys()].join(), [...table.values()].join(), table.delete("a"), table.size);
  table = new Map();
  console.log(table.size);
  return () => table.set("k", 9).get("k");
}
console.log(run()());
var top = new Map([["t", "v"]]);
function read() { return top.get("t"); }
console.log(read(), top instanceof Map);
