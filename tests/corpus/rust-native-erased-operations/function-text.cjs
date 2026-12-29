// The source text of functions.
function outer(a, b) {
  function inner(x) { return x + "é→"; }
  const arrow = (y) => inner(y);
  return [inner, arrow];
}
class K { m(q) { return q; } static s() { return 1; } }
const Derived = class extends K { static label = "class"; };
console.log(K.toString(), String(Derived), Function.prototype.toString.call(K));
const [i, a] = outer();
console.log(outer.toString());
console.log(i.toString(), "|", String(a), "|", `${K.s}`);
console.log(new K().m.toString());
console.log(outer.name, outer.length, i.name, i.length, a.name, a.length, K.s.name);
const o = { p() { return 2; }, q: function (z) { return z; }, r: async (w, v) => w };
for (const k of Object.keys(o)) console.log(k, o[k].name, o[k].length, o[k].toString());
console.log([1, 2].map(String), String.name, String.length);
