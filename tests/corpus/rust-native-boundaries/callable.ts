// @rust-only
// @no-engine
const result = Object.assign({ value: 0 }, { get value() { return 1; } });
console.log(result.value);
const obj = { value: 1 };
Object.defineProperty(obj, 'value', { value: 2 });
console.log(obj.value);
Object.defineProperty(obj, 'value', { get() { return 3; }, enumerable: true, configurable: true });
console.log(obj.value);
const decorated = Object.assign((n: number) => n, { value: 1 });
const erased: unknown = decorated;
const extra = Object.assign(decorated, { extra: 2 });
console.log(erased === decorated, extra.extra, decorated(7));
const roundTrip = decorated as unknown as typeof decorated;
console.log(roundTrip(7), roundTrip.value);
