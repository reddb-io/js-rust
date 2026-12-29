// @ts-nocheck
// @rust-only
// @no-engine
console.log(String.fromCodePoint(...[65, 66]));
console.log(String.fromCharCode(...new Uint8Array([65])));
const make = String.fromCharCode;
console.log(make(65));
