// @rust-only
// @no-engine
const set = new Set<unknown>([,]);
console.log(set.size, set.has(undefined));
const flags = new Set<boolean>();
flags.add(false);
console.log(flags.size, flags.has(false));
