'use strict';
function read(items, i) {
  return items[i];
}
const numbers = [1, 2, 3];
const words = 'name'.split('=');
const missing = words[1];
console.log(missing, typeof missing, missing === undefined, missing || 'fallback');
console.log(read(numbers, numbers.length), numbers[10] + 1, Math.max(numbers[0], numbers[8]));
console.log(words[1]?.length, words[0]?.length);
try {
  console.log(words[1].length);
} catch (error) {
  console.log(error.name);
}
const rows = [{ id: 1 }];
console.log(rows[3], rows[3] === undefined, rows[0].id);
