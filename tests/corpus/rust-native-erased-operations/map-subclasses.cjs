// Classes that extend Map, seeded with entries.
class B7 extends Map {}
class C1 extends Map { constructor(entries, tag) { super(entries); this.tag = tag; } }
function one(Constructor, value) { return new Constructor(value); }
console.log(new B7([["a", 1]]).get("a"));
console.log(one(B7, [["a", 1]]).get("a"));
console.log(one(C1, [["a", 1]]).get("a"));
console.log(one(B7, new Map([["z", 2]])).get("z"));
class Upper extends Map { set(key, value) { return super.set(String(key).toUpperCase(), value); } }
console.log([...new Upper([["a", 1], ["b", 2]]).keys()].join(), new Upper([["a", 1]]).get("A"));
try { new B7([1]); } catch (error) { console.log(error.name, error.message); }
console.log(new B7().size, new B7(null).size, new C1(undefined, "t").tag);
const arrow = () => 1;
for (const value of [arrow, () => 2, async function a() {}, { m() {} }.m, function ok() {}]) {
  try { console.log(typeof Reflect.construct(value, [])); } catch (error) { console.log(error.name); }
}
