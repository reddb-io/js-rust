// @rust-only
// @no-engine
async function run() {
  const source = new ReadableStream({
    start(c) { c.enqueue(new Uint8Array([7])); c.close(); }
  });
  const transform = new TransformStream({
    start() { console.log(typeof TransformStream); },
    async transform(chunk, c) { c.enqueue(chunk); },
    async flush(c) { c.enqueue(new Uint8Array([9])); }
  });
  const reader = source.pipeThrough(transform).getReader();
  console.log((await reader.read()).value[0]);
  console.log((await reader.read()).value[0]);
  console.log((await reader.read()).done);
}
run();
