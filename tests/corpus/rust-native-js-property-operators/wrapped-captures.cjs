// Lazy CommonJS wrappers where a subclass extends a base class that captures
// bindings of another module factory.
var __getOwnPropNames = Object.getOwnPropertyNames;
var __commonJS = (cb, mod) => function __require() {
  return mod || (0, cb[__getOwnPropNames(cb)[0]])((mod = { exports: {} }).exports, mod), mod.exports;
};
var require_reader = __commonJS({
  "reader.js"(exports2) {
    "use strict";
    Object.defineProperty(exports2, "__esModule", { value: true });
    var prefix = "r:";
    var Reader = class {
      constructor(root) {
        this.root = prefix + root;
        this.peek = () => prefix + "peek";
      }
      describe() {
        return this.root + " " + prefix;
      }
    };
    exports2.default = Reader;
    exports2.rename = (value) => {
      prefix = value;
    };
  }
});
var require_async = __commonJS({
  "async.js"(exports2) {
    "use strict";
    var reader_1 = require_reader();
    var suffix = "!";
    var AsyncReader = class extends reader_1.default {
      constructor(root) {
        super(root);
        this.kind = "async";
      }
      describe() {
        return this.kind + " " + super.describe() + suffix;
      }
    };
    exports2.default = AsyncReader;
  }
});
var require_deep = __commonJS({
  "deep.js"(exports2) {
    "use strict";
    var async_1 = require_async();
    var DeepReader = class extends async_1.default {
      describe() {
        return "deep " + super.describe();
      }
    };
    exports2.default = DeepReader;
  }
});
var async_1 = require_async();
var deep_1 = require_deep();
var reader = new async_1.default("x");
var deep = new deep_1.default("y");
console.log(reader.describe(), reader.root, reader.peek());
console.log(deep.describe(), deep.root, deep.peek());
require_reader().rename("s:");
console.log(reader.describe(), reader.peek(), new async_1.default("z").describe(), new deep_1.default("w").root);
var Base = require_reader().default;
console.log(reader instanceof Base, deep instanceof async_1.default, new Base("y").describe());

// A top-level subclass of a class returned by a factory that captures a local.
function make() {
  const tag = "made";
  return class {
    constructor() {
      this.tag = tag;
    }
  };
}
const Made = make();
class FromMade extends Made {}
console.log(new FromMade().tag);
