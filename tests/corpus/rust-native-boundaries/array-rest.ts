// @rust-only
// @no-engine
class C {
  constructor(...items: string[]) { console.log(items.length); }
  method(...items: string[]): number { return items.length; }
}
console.log(new C('x').method('x'));
const sized = (...items: [string, ...string[]]) => items.length;
console.log(sized('a'));
function withPrefix(prefix: string, ...items: string[]): string { return prefix; }
const bound = withPrefix.bind(null, 'prefix', 'tail');
console.log(bound());
function lengthOf(...items: string[]): number { return items.length; }
const source = ['a'];
console.log(lengthOf(...source));
const callback: (item: string) => string = (...items: string[]) => items.join('|');
console.log(callback('x'));
const join = (...items: string[]) => items.join('|');
const scalar = join as unknown as (item: string) => string;
console.log(scalar('a'));
