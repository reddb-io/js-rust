// @ts-nocheck
// @rust-only
// @no-engine
function run(value: number) { switch (value) { default: const local = 2; return local; } }
console.log(run(1));
outer: switch (1) { default: break outer; }
switch (new Set([1])) { default: console.log('set'); break; }
