// @rust-only
// @no-engine
type Part = { type: "text"; text: string } | { type: "image"; url: string };
function preview(content: string | Part[]) {
  return content.slice(0, 2) + (content.length > 2 ? "..." : "");
}
console.log(preview("abcd"));
console.log(preview([{ type: "text", text: "one" }, { type: "image", url: "pic" }]));
console.log(preview([]) === "");
console.log("x" + [1, 2]);

const order: string[] = [];
const part = { toString: () => { order.push("convert"); return "one"; } };
function suffix(): string {
  order.push("suffix");
  return "!";
}
console.log([part].slice(0, 1) + suffix(), order.join(","));
