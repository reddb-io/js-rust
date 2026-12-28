// Shapes real programs use for state they clear and refill.
const EventEmitter = require("node:events");
class Job extends EventEmitter {
  constructor(id) { super(); this.id = id; this.result = ""; this.done = false; this.children = []; this.timer = undefined; }
  finish(value) { this.result = value; this.done = true; this.children = null; this.emit("done", this); return this; }
  toString() { return `job ${this.id} ${this.result}`; }
}
let running = new Job(1);
let history = [running];
running.on("done", (job) => { history.push(job); running = null; });
const before = running;
running.finish("ok");
console.log(String(before), history.length, running, before.children);
running = running || new Job(2);
console.log(running.id, running.children.length);

function parse(text) {
  let buffer = "", quote = null, tokens = [], depth = 0;
  for (const ch of text) {
    if (quote) { if (ch === quote) { tokens.push(buffer); buffer = null; quote = null; } else buffer += ch; continue; }
    if (ch === "'" || ch === '"') { quote = ch; buffer = ""; continue; }
    if (ch === " ") { if (buffer) tokens.push(buffer); buffer = ""; continue; }
    buffer = (buffer || "") + ch;
  }
  if (buffer) tokens.push(buffer);
  return { tokens, buffer, quote, depth };
}
console.log(JSON.stringify(parse("ab 'c d' e")), JSON.stringify(parse("x 'y'")));

var options = { retries: 3, base: "/tmp", nested: { on: true } };
function reset() { options.retries = undefined; options.base = null; options.nested = null; }
const saved = { ...options };
reset();
console.log(JSON.stringify(options), JSON.stringify(saved), Object.keys(options).join());
const { retries = 9, base } = options;
console.log(retries, base, `${options.base}`, options.nested?.on);

function find(list, name) {
  let found = list[0];
  found = list.find((item) => item.name === name);
  return found;
}
console.log(JSON.stringify(find([{ name: "a" }], "a")), find([{ name: "a" }], "b"));
function firstOf(list) { let item = "none"; item = list.pop(); if (!item) return { item, type: typeof item }; return { item, type: typeof item }; }
console.log(JSON.stringify(firstOf(["x"])), JSON.stringify(firstOf([])));

let handler = () => 1;
const run = () => (handler ? handler() : "no handler");
console.log(run()); handler = null; console.log(run()); handler = () => 2; console.log(run());
let state = { count: 1 };
const read = () => state && state.count;
state = null; console.log(read()); state = { count: 5 }; console.log(read());
let cached = 0;
const get = () => { if (cached == null) cached = 42; return cached; };
cached = null; console.log(get() + 1);
if (process.argv.length > 100) { var late = "set"; }
console.log(late, { late }, [late], `${late}`, late === undefined, late?.length, (late || "fallback").length);
