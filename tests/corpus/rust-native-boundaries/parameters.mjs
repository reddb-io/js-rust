// @ts-nocheck
// @rust-only
// @no-engine
/** @param {string} key @returns {string} */ function f(key) { return key; }
console.log(f(undefined));
/** @type {(key: string) => void} */ const g = (key) => console.log(key);
g('ok');
g(undefined);
let selected = g;
selected = function (key) { console.log('replacement', key === undefined, key); };
selected('next');
selected();
/** @param {string} key */ const h = (key) => console.log(key.trim());
try { h(undefined); } catch (e) { console.log(e.name); }
