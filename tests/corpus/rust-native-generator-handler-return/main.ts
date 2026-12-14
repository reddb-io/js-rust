// @rust-only
// @no-engine
type Context = { count: number };
type Item = { value: number };
type Handler = (input: unknown, ctx: Context) => unknown;

function make(delta: number): Handler {
  return async function* stream(input: unknown, ctx: Context) {
    console.log("begin", input);
    yield { value: ctx.count + delta };
    yield { value: ctx.count + delta + 1 };
  };
}

async function run() {
  const f = make(2);
  const values = f("id", { count: 5 }) as AsyncIterable<Item>;
  console.log("created");
  for await (const item of values) console.log("read", item.value);
}
run();
export {};
