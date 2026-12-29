// @rust-only
// @no-engine
type S = { kind: 'a'; value: string } | { kind: 'b'; count: number };
function flag(s: S): S & { flag: boolean } { return { ...s, ...{ flag: true } }; }
type WithOptions = { kind: 'a'; value: string; f?: boolean } | { kind: 'a'; value: string; g?: string } | { kind: 'b'; count: number; f?: boolean };
function clone(s: S): WithOptions { return { ...s }; }
type WithNumber = { kind: 'a'; value: number } | { kind: 'b'; count: number; value: number };
function replace(s: S): WithNumber { return { ...s, value: 2 }; }
console.log(flag({kind: 'b', count: 1}).kind, clone({kind: 'a', value: 'x'}).kind, replace({kind: 'a', value: 'x'}).value);
function cast(source: { a: number; extra: string }): { a: string } {
  return { ...source } as unknown as { a: string };
}
function branch(flag: boolean): { a: string } {
  return { ...(flag ? { a: 'x' } : { a: 1 }) } as unknown as { a: string };
}
function optional(source: { a?: number }): { a: string } {
  return { a: 'x', ...source } as unknown as { a: string };
}
function dictionary(source: Record<string, string>) { return { a: 'a', ...source }; }
console.log(cast({ a: 1, extra: 'x' }).a, branch(true).a, optional({}).a, dictionary({ b: 'b' }).a);
const enabled = true;
const result: { a: string; b?: string } = { a: 'a', ...(enabled && { b: 'b' }) };
console.log(result.a, result.b, Object.hasOwn({ a: 'a' }, Symbol('a')));
