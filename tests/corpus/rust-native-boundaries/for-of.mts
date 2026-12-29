// @ts-nocheck
// @rust-only
// @no-engine
for (var value of [1]) console.log(value);
let target = 0;
for (target of [2]) console.log(target);
for (const [[item]] of [[[3]]]) console.log(item);
for (const { item } of [{ item: 4 }]) console.log(item);
async function run() { for await (const item of [5]) console.log(item); }
run();
for (const item of new Set([6])) console.log(item);
for (const item of new Map([[1, 2]])) console.log(item);
for (const item of [] as const) console.log(item);
outer: for (const item of [7]) { console.log(item); break outer; }
const values = [1];
const index = 0;
values[index] = 2;
values[0.5] = 3;
console.log(values[0], values[0.5]);
