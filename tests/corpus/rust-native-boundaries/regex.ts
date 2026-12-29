// @ts-nocheck
// @rust-only
// @no-engine
console.log('x'.replace(/x/, (text: string): string => text + '!'));
function replace(re: RegExp | undefined): string { return 'x'.replace(re, 'y'); }
console.log(replace(undefined));
