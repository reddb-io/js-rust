// @rust-only
// @no-engine
export {};

console.log([1, 2].reduce((a, b) => a + String(b), ''));
console.log(['a', 'b'].reduce((a, b) => a + b));
const letters = ['b', 'a'];
const numbers = [3, 1];
console.log(letters.sort((a, b) => a.localeCompare(b)), numbers.sort());

function slice(value: number[] | undefined) { return value!.slice(); }
function some(value: number[] | undefined) { return value!.some(() => true); }
function every(value: number[] | undefined) { return value!.every(() => true); }
try { slice(undefined); } catch (error) { console.log('slice', error instanceof TypeError); }
try { some(undefined); } catch (error) { console.log('some', error instanceof TypeError); }
try { every(undefined); } catch (error) { console.log('every', error instanceof TypeError); }
