// @ts-nocheck
// @rust-only
// @no-engine
console.log({ valueOf: () => 1 } < 2);
console.log(2 < { toString: () => '3' });
console.log(({ valueOf: () => 1 } as number) < 2);
console.log(2 < ({} as unknown as number));
