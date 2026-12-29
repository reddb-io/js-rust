'use strict';

function Label(value) { this.value = value; }
Label.prototype.show = function () { return this.value; };
const Tagged = (Parent) => class extends Parent {
  tag() { return 'tag'; }
};
const Labeled = Tagged(Label);
const labeled = new Labeled('sample');
console.log(labeled.tag(), labeled.show(), labeled instanceof Label);

// A bundle's namespace may export a wrapped factory. The argument of the
// outer factory is itself the class produced by a detached call.
const __name = (fn, name) => Object.defineProperty(fn, 'name', { value: name, configurable: true });
const __commonJS = (sources) => () => {
  const exports = {};
  sources[Object.keys(sources)[0]](exports);
  return exports;
};
const load = __commonJS({
  'features.js'(exports) {
    const First = __name((Parent) => {
      return class extends Parent {
        first() { return 'first'; }
      };
    }, 'First');
    const Second = __name((Parent) => class extends Parent {
      second() { return 'second'; }
    }, 'Second');
    exports.First = First;
    exports.Second = Second;
  }
});
const features = load();
const Root = class {
  constructor(label) { this.label = label; }
  describe() { return this.label; }
};
const Both = (0, features.Second)((0, features.First)(Root));
const both = new Both('base');
console.log(both.describe(), both.first(), both.second(), both instanceof Root);
