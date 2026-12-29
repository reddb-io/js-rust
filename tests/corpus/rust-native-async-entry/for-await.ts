// @rust-only
// @no-engine
export {};

async function* values() {
  try {
    yield 1;
    yield 2;
  } finally {
    console.log("closed");
  }
}

Promise.resolve(0).then(() => console.log("queued"));
await Promise.resolve(1);
console.log("before");
for await (const item of values()) {
  console.log("item", item);
  break;
}
console.log("after");
