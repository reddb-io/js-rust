// @rust-only
// @no-engine
class Left { name() { return "left"; } }
class Right { name() { return "right"; } }
function choose(options) {
  return { rows: options?.rows ?? [{ item: new Left() }, { item: new Right() }] };
}
const { rows } = choose({});
console.log(rows[0].item.name(), rows[1].item.name());
const original = [{ item: new Right() }];
console.log(choose({ rows: original }).rows === original);
const key = "name", flag = true, one = { [key]: "v" }, other = [{ [key]: "other" }];
const table = { rules: [
  ["a", [one]],
  ["b", other],
  ["c", other, "d"],
  ["e", [{ [key]: "value" }, flag]],
  ["f", [{ func: "get", args: [one, "x"] }, flag]]
] };
console.log(JSON.stringify(table));
