// @ts-nocheck
// @rust-only
// @no-engine
const optional: ['a'?] = ['a'];
const variadic: readonly ['a', ...string[]] = ['a', 'b'];
const objects = [{ value: 1 }] as const;
const numbers = [1] as const;
const tuple = ['a'] as const;
const alias = tuple as readonly string[];
console.log(optional.includes('a'), variadic.includes('b'), objects.includes(objects[0]));
console.log(numbers.includes(1, { valueOf() { console.log('offset'); return 0; } }));
console.log(alias.includes('a'));
function contains(a: readonly ['a'] | undefined) {
  return (a! as readonly string[]).includes('a');
}
try { console.log(contains(undefined)); }
catch (error) { console.log(error instanceof TypeError); }
const array: Array<number | undefined> = [undefined, 7];
console.log(array.includes(null as unknown as number), array.includes(7, null as unknown as number));
