// @rust-only
// @no-engine
export {};
function first(value: string | undefined): void {
  console.log(value === undefined, value);
}
function inspect(items: string[]): void {
  let next = 0;
  first(items[next++]);
  const record: { second?: string } = {};
  record.second = items[next++];
  console.log(next, record.second, record.second === undefined);
}
inspect([]);
inspect(["first"]);
inspect(["first", "last"]);
