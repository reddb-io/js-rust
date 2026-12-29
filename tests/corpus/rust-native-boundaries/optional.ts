// @ts-nocheck
// @rust-only
// @no-engine
const f = () => 1;
console.log(f?.());
const d = { f(){ return 1; } };
console.log(d?.f(), d.f?.());
const a: number[] = [1];
const b: number[] = a?.map(x => x);
console.log(b);
const dict: Record<string,number> = {};
const value: number = dict?.['absent'];
console.log(value, dict?.[Symbol('key')]);
const present: Record<string,number> = { x: 7 };
const found: number = present?.['x'];
console.log(found, value ?? 9);
function read(d:{a:number}|{b:number}|undefined){return d?.a}
console.log(read(undefined));
class Example {get x(){return 1}}
const e=new Example();
console.log(e?.x);
const tuple=[1] as const;
console.log(tuple?.[0]);
