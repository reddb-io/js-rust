// @ts-nocheck
// @rust-only
// @no-engine
console.log(Number.parseInt({toString(){return '7'}} as any, 10));
console.log(parseFloat({toString(){return '7.5'}} as unknown as string));
console.log(Number.parseInt('11', {valueOf(){return 2}} as any));
console.log(parseInt(['7'] as any, 10));
console.log(Number.parseFloat('7', ...[]));
