// @rust-only
// @no-engine
const pattern = new RegExp(/x/);
console.log('literal', pattern.test('x'), pattern.test('X'));
const original = /x/gi;
original.lastIndex = 2;
const copy = new RegExp(original);
console.log('copy', copy.flags, copy.lastIndex, copy.test('X'), original.lastIndex);

var map = new Map<string, number>();
map.set('key', 3);
console.log('map', map.get('key'), map.size);
var [value] = [1];
console.log('destructure', value);

console.log('before', read());
var hoisted = 1;
function read(): number | undefined { return hoisted; }
console.log('after', read());

var called: number | undefined = 1;
function clear(): void { called = undefined; }
if (called !== undefined) {
  clear();
  console.log('call', called);
}

var mapped: number | undefined = 1;
if (mapped !== undefined) {
  const items = [1].map(item => { mapped = undefined; return item; });
  console.log('map callback', mapped, items[0]);
}

function run(arg: number | null): void {
  var arg: number | null;
  const reset = (): void => { arg = null; };
  if (arg !== null) {
    reset();
    console.log('null', arg);
  }
}
run(1);
