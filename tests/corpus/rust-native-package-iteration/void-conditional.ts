function run(flag: boolean, a: (v: number) => void, b: (e: unknown) => void): void { flag ? a(1) : b(new Error("x")); }
run(true, (v) => console.log(v), (e) => console.log((e as Error).message));
run(false, (v) => console.log(v), (e) => console.log((e as Error).message));
const f = (flag: boolean, a: () => void) => flag ? a() : undefined;
console.log(f(true, () => {}));
