'use strict';
// Table 0 holds functions. Table 1 holds externrefs with limits 2..7.
// The exports exercise table.set/get, an imported externref identity function,
// ref.is_null and table.size/grow/fill against the same storage as JavaScript.
const bytes = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 37, 7, 96, 1, 111, 1, 111,
  96, 2, 127, 111, 0, 96, 1, 127, 1, 111, 96, 1, 111, 1, 127, 96,
  0, 1, 127, 96, 2, 111, 127, 1, 127, 96, 3, 127, 111, 127, 0, 2,
  12, 1, 3, 101, 110, 118, 4, 101, 99, 104, 111, 0, 0, 3, 8, 7,
  1, 2, 0, 3, 4, 5, 6, 4, 8, 2, 112, 0, 1, 111, 1, 2,
  7, 7, 72, 9, 9, 102, 117, 110, 99, 116, 105, 111, 110, 115, 1, 0,
  4, 114, 101, 102, 115, 1, 1, 3, 112, 117, 116, 0, 1, 4, 114, 101,
  97, 100, 0, 2, 4, 101, 99, 104, 111, 0, 3, 6, 105, 115, 78, 117,
  108, 108, 0, 4, 4, 115, 105, 122, 101, 0, 5, 6, 101, 120, 112, 97,
  110, 100, 0, 6, 4, 102, 105, 108, 108, 0, 7, 10, 58, 7, 8, 0,
  32, 0, 32, 1, 38, 1, 11, 6, 0, 32, 0, 37, 1, 11, 6, 0,
  32, 0, 16, 0, 11, 5, 0, 32, 0, 209, 11, 5, 0, 252, 16, 1,
  11, 9, 0, 32, 0, 32, 1, 252, 15, 1, 11, 11, 0, 32, 0, 32,
  1, 32, 2, 252, 17, 1, 11,
]);
const mod = new WebAssembly.Module(bytes);
const instance = new WebAssembly.Instance(mod, { env: { echo: value => value } });
const api = instance.exports;
const refs = api.refs;
const object = { token: 42 };
console.log('tables', api.functions.length, refs.length, api.functions === refs);
console.log('initial', refs.get(1) === null, api.isNull(null), api.isNull(undefined));
const base = refs.grow(4);
refs.set(0, undefined);
refs.set(base, null);
refs.set(base + 1, true);
refs.set(base + 2, false);
refs.set(base + 3, object);
console.log('stored', base, api.size(), api.read(0), api.read(2), api.read(3), api.read(4));
console.log('identity', api.read(5) === object, api.echo(object) === object);
api.put(0, object);
console.log('changed', refs.get(0) === object, api.expand(object, 1), refs.get(6) === object);
api.fill(1, undefined, 2);
console.log('filled', refs.get(1), refs.get(2), refs.get(3), api.expand(null, 1));
try { refs.set(7, true); } catch (err) { console.log('set', err.name); }
try { refs.grow(1); } catch (err) { console.log('grow', err.name); }
try { api.read(7); } catch (err) { console.log('read', err.name); }
// Keep an instance reachable through its own externref for the heap audit.
refs.set(0, refs);
