// The lazy CommonJS wrapper shape bundlers emit: classes live in factory
// locals, travel through `exports` and are reached through dynamic values.
var __getOwnPropNames = Object.getOwnPropertyNames;
var __commonJS = (cb, mod) => function __require() {
  return mod || (0, cb[__getOwnPropNames(cb)[0]])((mod = { exports: {} }).exports, mod), mod.exports;
};
var require_reader = __commonJS({
  "reader.js"(exports2) {
    "use strict";
    Object.defineProperty(exports2, "__esModule", { value: true });
    var Reader = class {
      constructor(root) {
        this.root = "r:" + root;
      }
      describe() {
        return this.root;
      }
      join(left, right) {
        return this.root + "/" + left + "/" + right;
      }
    };
    exports2.default = Reader;
  }
});
var require_async = __commonJS({
  "async.js"(exports2) {
    "use strict";
    var reader_1 = require_reader();
    var AsyncReader = class extends reader_1.default {
      constructor(root) {
        super(root);
        this.kind = "async";
      }
      describe() {
        return this.kind + " " + super.describe();
      }
    };
    exports2.default = AsyncReader;
  }
});
var reader_1 = require_reader();
var plain = new reader_1.default("p");
console.log(plain.root, plain.describe(), plain.join("a", "b"));
var async_1 = require_async();
var derived = new async_1.default("x");
console.log(derived.describe(), derived.root, derived.join(1, 2));
console.log(derived instanceof reader_1.default, plain instanceof async_1.default);
