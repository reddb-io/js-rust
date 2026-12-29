// @rust-only
// @no-engine
// @ts-nocheck
let text = 'a';
text += 1;
console.log(text);

const record = { n: 1 };
const array = [1];
const dict: Record<string, number> = { n: 1 };
record.n += 2;
array[0] += 2;
dict.n += 2;
console.log(record.n, array[0], dict.n);
record.n |= 4;
array[0] <<= 2;
console.log(record.n, array[0]);

class Counter {
  #n = 1;
  increment() {
    this.#n += 2;
    return this.#n;
  }
}
console.log(new Counter().increment());

let number = 1;
const rhs: any = 2;
number += rhs;
console.log(number, typeof number);
