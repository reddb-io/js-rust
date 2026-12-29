'use strict';
let count = 1;
class Thing { value() { return count; } }
function next() { return ++count; }
globalThis.tries = (globalThis.tries || 0) + 1;
console.log('failed-init', next(), new Thing().value());
if (globalThis.tries < 2) throw new Error('boom');
module.exports = 1;
