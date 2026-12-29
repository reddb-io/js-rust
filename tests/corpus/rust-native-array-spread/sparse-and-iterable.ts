// @rust-only
// @no-engine
export {};

const dynamic: any = [1, 2];
const chars = 'ab';
const set = new Set([1]);
const tuple: readonly [number, ...number[]] = [1, 2];
const pair: [number, number] = [...([1, 2] as const)];
console.log([...dynamic].length, [...chars].length, [...set].length, [...tuple].length, pair.length);
const sparse = [1,,...[2]];
const input = [1,,2];
const dense = [...input];
console.log(sparse.length, sparse, dense.length, dense);
function spreadMissing(missing: number[] | undefined) {
  try { console.log([...missing!].length); }
  catch (error) { console.log(error instanceof TypeError); }
}
spreadMissing(undefined);
