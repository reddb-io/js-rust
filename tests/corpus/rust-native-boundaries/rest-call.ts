// @ts-nocheck
// @rust-only
// @no-engine
function first(head: string, ...tail: string[]): string { return head; }
const args = ['x'];
console.log(first(...args));
