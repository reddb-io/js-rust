'use strict';
// A stored Date constructs with its arguments. Calling it returns the current
// local time as a string and ignores the arguments, even a symbol.
const holder = { instanceOf: Date };
const epoch = new holder.instanceOf(0);
console.log(epoch instanceof Date, epoch.getTime());
const now = holder.instanceOf(Symbol('unused'));
console.log(typeof now, now.includes('GMT'), now !== 'Invalid Date');
