// @rust-only
// @no-engine
const print = console.log;
print();
print(1);
print('one', 'two');
print({ value: 1 });
const typed: (n: number) => void = console.log;
typed(1);
console.log(print.length, print.name);
console.log({ value: 1 });
const instance = console;
instance.log('object alias');
