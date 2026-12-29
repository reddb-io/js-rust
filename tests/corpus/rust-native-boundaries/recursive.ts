// @rust-only
// @no-engine
interface WithMap { self: WithMap; invalid: Map<string, number> | string; }
function first(value: WithMap): number { return 1; }
interface WithMethod { self: WithMethod; method(): number; }
function second(value: WithMethod): number { return 2; }
console.log(first, second);
interface A { children: A[]; value: number; }
interface B { children: B[]; value: number; }
function read(value: A): number { return value.value; }
const b: B = { value: 3, children: [] };
console.log(read(b));
