function main() {
  const seen = [];
  for (const value of new Set([1, 2])) seen.push(value);
  for (const [key, value] of new Map([["k", 3]])) seen.push(key + value);
  console.log(JSON.stringify(seen));
}
main();
