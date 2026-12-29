// @ts-nocheck
// @rust-only
// @no-engine
const pair = ['x', 'y'] as const;
function read(key: string) { return pair[key as any]; }
let big = 0n;
let flag = true;
console.log(read('0'), read('2'), pair[big as any], pair[flag as any]);
const optional: [number?] = [1];
function readOptional(key: number) { console.log(optional[key]); }
readOptional(0);
readOptional(1);
const numbers = [1, 2] as const;
function readNumber(key: number): number { return numbers[key]; }
console.log(readNumber(0), readNumber(9));
