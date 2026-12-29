// @rust-only
// @no-engine
console.log(`${{ value: 1 }}`);
const value = { toString: () => 'effect' }; console.log(`${value}`);
console.log([{ value: 1 }].join(','));
console.log([1, , 3].join(','));
