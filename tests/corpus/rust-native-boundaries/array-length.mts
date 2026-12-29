// @ts-nocheck
// @rust-only
// @no-engine
function lengthOf(x: number[] | string): number { return x.length; }
console.log(lengthOf('abc'), lengthOf([1, 2]));
function record(x: { length: number } | null): number { return x.length; }
function computed(x: number[] | null): number { const key = () => 'length'; return x[key()]; }
function write(x: number[] | null): void { x.length = 0; }
function item(): number { console.log('argument'); return 1; }
function push(x: number[] | null): void { x.push(item()); }
function read(x: string[] | null): void { const value: string = x[0]; console.log(value); }
function optional(x: number[] | null): number | undefined { return x?.length; }
console.log(optional(null), optional([1]));
try { console.log(record(null)); } catch (e) { console.log('record', e instanceof TypeError); }
try { console.log(computed(null)); } catch (e) { console.log('computed', e instanceof TypeError); }
try { write(null); } catch (e) { console.log('write', e instanceof TypeError); }
try { push(null); } catch (e) { console.log('push', e instanceof TypeError); }
try { read(null); } catch (e) { console.log('read', e instanceof TypeError); }
const a = [0];
push(a);
console.log(a.join(','));
