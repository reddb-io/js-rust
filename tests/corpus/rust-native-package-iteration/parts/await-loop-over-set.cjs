async function main() {
  const seen = [];
  for await (const value of new Set([1, Promise.resolve(2)])) seen.push(value);
  for await (const [key, value] of new Map([["k", 3]])) seen.push(key + value);
  console.log(JSON.stringify(seen));
}
main().catch((e) => console.log(e.message));
