// Optional preload for an explicitly chosen trusted Node test. Capture source,
// never return values. The original Function performs all evaluation here.
const { writeFileSync } = require("node:fs");
const output = process.env.JS_RUST_FUNCTION_PROFILE_OUT;
if (!output) throw new Error("Set JS_RUST_FUNCTION_PROFILE_OUT to a fresh path");
const samples = new Set();
function record(args) {
  if (args.length < 2 || !args.every(value => typeof value === "string")) return;
  if (!args.slice(0, -1).every(name => /^[a-zA-Z_$][a-zA-Z0-9_$]*$/.test(name))) return;
  samples.add(JSON.stringify(args));
}
globalThis.Function = new Proxy(Function, {
  apply(target, receiver, args) {
    const fn = Reflect.apply(target, receiver, args);
    record(args);
    return fn;
  },
  construct(target, args, newTarget) {
    const fn = Reflect.construct(target, args, newTarget);
    record(args);
    return fn;
  },
});
process.on("exit", code => {
  if (code === 0 && samples.size) writeFileSync(output, "[" + [...samples].sort().join(",") + "]\n", { flag: "wx" });
});
