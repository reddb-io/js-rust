function a() { return [].slice.call(arguments, 1); }
function b() { return Array.prototype.slice.call(arguments).concat([].concat.apply([], [[1], [2, 3]])); }
function c(list) { return [].map.call(list, (x) => x * 2); }
function d(str) { return [].map.call(str, (c) => c.toUpperCase()).join(""); }
function e(list) { const out = []; [].push.apply(out, list); [].push.call(out, 9); return out; }
function f(list) { return [].filter.call(list, Boolean).length + "," + [].indexOf.call(list, 3) + "," + [].join.call(list, "-"); }
console.log(JSON.stringify([a(1, 2, 3), b("x"), c([1, 2]), d("abc"), e([1, 2]), f([0, 3, 4])]));
const parse = () => { return [{ demanded: [] }, a(0, 5, 6), undefined]; };
let [parsed, callerArguments, length] = parse();
const args = [].slice.call(callerArguments);
while (args.length && args[args.length - 1] === undefined) args.pop();
length = length || args.length;
console.log(args.length, length, parsed.demanded.length);
[].forEach.call([1, 2], function (v, i) { console.log(this.tag, v, i); }, { tag: "t" });
const slice = [].slice;
console.log(slice.call([1, 2, 3], 1).join(), [].reduce.call([1, 2, 3], (x, y) => x + y, 0), [].some.call([1], (x) => x > 0), [].every.call([1], (x) => x > 1));
