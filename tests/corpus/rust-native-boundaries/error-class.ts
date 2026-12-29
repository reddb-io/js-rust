// @rust-only
// @no-engine
class Block extends Error { static { console.log('static'); } }
class AsyncFault extends Error {
  async method(): Promise<number> { return Math.max(await Promise.resolve(1), 1); }
}
new AsyncFault().method().then(n => console.log(n));
class Private extends Error { get #field(): number { return 1; } }
class Fault extends Error {
  constructor(message: string) { super(message); if (message === '') return; }
}
console.log(new Fault('').message);
function make() { return class extends Error {}; }
const Constructor = make();
console.log(new Constructor() instanceof Error);
const Unused = class extends Error { static value = console.log('initializer'); };
class GenericFault<T> extends Error {}
const generic = new GenericFault<number>('generic');
console.log(generic instanceof Error, generic.message);
const caused = new Error('message', { cause: 1 });
console.log(caused.message, caused.cause);
