const chunks = ["a", "b", "c"];
function make() {
  let index = 0;
  const pull = async (controller) => {
    if (index < chunks.length) {
      controller.enqueue(new TextEncoder().encode(chunks[index++]));
    } else {
      controller.close();
    }
  };
  function cancel(reason) {
    console.log("cancelled");
  }
  return new ReadableStream({ pull, cancel });
}

async function main() {
  const reader = make().getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    console.log(value.length, value[0]);
  }
  const other = make().getReader();
  console.log((await other.read()).value[0]);
  await other.cancel("stop");
  console.log("end");
}
main();
