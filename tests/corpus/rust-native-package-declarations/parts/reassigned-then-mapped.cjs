var path = require("path");
var path_1 = require("path");
function processValue(key, val) {
  let value = Array.isArray(val) ? val.map(function (v) { return v; }) : val;
  if (key) {
    if (Array.isArray(val)) value = val.map(path.normalize);
    else value = path.normalize(val);
  }
  return value;
}
console.log(processValue(true, "a//b/../c"), processValue(true, ["x/./y", "z//w"]).join(), processValue(false, "q"));
async function get(url, client) {
  const filepath = decodeURIComponent(url.pathname);
  const list = await client.list((0, path_1.dirname)(filepath));
  const name = (0, path_1.basename)(filepath);
  const entry = list.find((e) => e.name === name);
  return entry ? entry.modifiedAt : "none";
}
const client = { async list(dir) { return [{ name: "f.txt", modifiedAt: dir }]; } };
get({ pathname: "/a%20b/f.txt" }, client).then((r) => console.log(r));
get({ pathname: "/a/g.txt" }, client).then((r) => console.log(r));
