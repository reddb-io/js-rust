// @rust-only
// @no-engine
const match = 'abc'.match('b');
if (match !== null) console.log(match[0], match.index, match.input);
const capture = 'abc'.match('(b)');
if (capture !== null) console.log(capture[1]);
console.log('abc'.match('z') === null);
