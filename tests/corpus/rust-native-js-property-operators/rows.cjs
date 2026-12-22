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
  ["g", [one, "word"]],
  ["f", [{ func: "get", args: [one, "x"] }, flag]]
] };
console.log(JSON.stringify(table));
const code = -1, url = "{url}";
const express = { backend: "S3Express", authSchemes: [{ name: "s3" }] };
const plain = { authSchemes: [{ name: "sigv4" }] };
const endpoints = { results: [[code, "refused"], [url, plain], [url, express]] };
console.log(JSON.stringify(endpoints), endpoints.results[2][1] === express);
express.backend = "changed";
console.log(endpoints.results[2][1].backend, Object.keys(endpoints.results[2][1]).join());
const regional = { schemes: [{ name: "s3", region: "r" }] };
const multi = { schemes: [{ name: "a", region: "x", regions: ["*"] }, { name: "b", region: "y" }] };
const global = { schemes: [{ name: "c", regions: ["*"] }] };
const signing = { results: [[code, "refused"], [url, regional], [url, multi], [url, global]] };
const first = signing.results[3][1].schemes[0];
console.log(JSON.stringify(signing), signing.results[3][1] === global);
console.log(Object.keys(first).join(), "region" in first, first.region);
