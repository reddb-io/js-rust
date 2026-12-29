async function main() {
  let item, seen = [];
  for await ([item] of [Promise.resolve([5]), [6]]) seen.push(item);
  for await (const value of new Set([1, Promise.resolve(2)])) seen.push(value);
  for await (const [key, value] of new Map([["k", 3]])) seen.push(key + value);
  const sync = [1, 2][Symbol.asyncIterator];
  console.log(JSON.stringify(seen), sync === undefined, item);
  for await (seen.last of (function* () { yield 7; yield Promise.resolve(8); })());
  console.log(seen.last);
}
main();
