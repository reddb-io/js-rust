// Classes assigned inside a bundler's lazy module initializer keep their identity,
// can be extended, and keep their static methods.
var __esm = (fn, res) => function () { return fn && (res = (0, fn[Object.keys(fn)[0]])(fn = 0)), res; };
var TAG = Symbol.for("tag");
function label(value) { return "label " + value; }

var Base;
var init_base = __esm({
  "base.ts"() {
    Base = class _Base {
      constructor(x) { this.x = x; this[TAG] = true; }
      hi() { return "hi " + this.x; }
      static isBase(value) { return TAG in value; }
      static named(name) { const parts = [name]; return label(parts.join()); }
      static make() { return new _Base(1); }
    };
  }
});

var Derived;
var init_derived = __esm({
  "derived.ts"() {
    init_base();
    Derived = class extends Base {
      static kind() { return "derived"; }
      yo() { return "yo " + this.x; }
    };
  }
});

init_derived();
var derived = new Derived(5);
console.log(derived.hi(), derived.yo(), derived instanceof Base, derived instanceof Derived);
console.log(Base.isBase(derived), Base.named("a"), Derived.kind(), Derived.isBase(derived), typeof Derived.named);

var Plain = class { static who() { return "plain"; } };
Object.defineProperty(Plain, "hidden", { value: 7, configurable: true });
class Sub extends Plain {}
console.log(Sub.who(), Sub.hidden, "hidden" in Sub, Object.keys(Plain).join());
Base.extra = 5;
console.log(Derived.extra, "extra" in Derived, "named" in Derived, "named" in Base, Object.keys(Base).join());
