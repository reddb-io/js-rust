// @rust-only
// @no-engine
const set = new Set<string>();
const direct: unknown = set;
const nested: unknown = { set };
const array: unknown = [set];
function read(set: Set<string>): boolean { return set.has('x'); }
const callback: unknown = read;
console.log(typeof direct, typeof nested, typeof array, typeof callback);
console.log(direct === set, (nested as any).set === set, (array as any)[0] === set);
