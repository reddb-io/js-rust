// @rust-only
// @no-engine
let hits = 0;
const target = { a: 0, b: 1 };
function receiver() { hits++; return target; }
function key() { hits++; return 'a'; }
function rhs() { hits++; return 7; }
console.log(receiver()[key()] ||= rhs(), hits);
console.log(receiver()[key()] ||= rhs(), hits);
console.log(receiver().b &&= 0, hits);
console.log(receiver().b &&= rhs(), hits);
const score = { valueOf() { hits++; return 3; } };
console.log(score < 5, 5 >= score, hits);
