// @ts-nocheck
// @rust-only
// @no-engine
export {};
declare global { interface String { toString(): string; valueOf(): string; } }
console.log('x'.toString(), 'x'.valueOf());
function stringify(value: string | null): string {
  return value.toString();
}
console.log(stringify('text'));
try {
  console.log(stringify(null));
} catch (error) {
  console.log(error instanceof TypeError);
}
