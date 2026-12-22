// @rust-only
// @no-engine
function mark(value) { console.log(value); return value; }
function capture(ctor, label) { ctor.label = label; }
const Example = class {
  static before = mark("first");
  static { capture(this, "middle"); }
  static after = mark("last");
};
console.log(Example.label, Example.before, Example.after);
class Declared {
  static { capture(this, "declared"); }
}
console.log(Declared.label);
