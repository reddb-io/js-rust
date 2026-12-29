function source(limit) {
  let index = 0;
  return {
    [Symbol.asyncIterator]() {
      return {
        async next() {
          index++;
          return index <= limit ? { done: false, value: { value: index } } : { done: true, value: undefined };
        },
      };
    },
  };
}

async function wrap(iterable) {
  const asyncIterator = iterable[Symbol.asyncIterator]();
  const firstEvent = await asyncIterator.next();
  if (firstEvent.done) return iterable;
  return {
    name: "wrapped",
    async *[Symbol.asyncIterator]() {
      yield firstEvent.value;
      while (true) {
        const { done, value } = await asyncIterator.next();
        if (done) break;
        yield value;
      }
    },
    *numbers() {
      yield this.name.length;
      yield 2;
    },
  };
}

async function main() {
  const wrapped = await wrap(source(3));
  for await (const event of wrapped) console.log(event.value);
  for (const n of wrapped.numbers()) console.log(n);
  console.log([...wrapped.numbers()].join(","), wrapped.name);
  for await (const event of await wrap(source(0))) console.log("never", event);
  console.log("done");
}
main();
