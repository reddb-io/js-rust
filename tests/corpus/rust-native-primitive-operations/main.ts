// @rust-only
// @no-engine
const value = { id<T>(input: T): T { return input; } };
console.log(value.id(1));
console.log(("7" as unknown as number).toString());
const values = [1, 2];
console.log(Math.min(...values));
