// TypeScript's namespace merge on a function, as bundled packages emit it.
var __getOwnPropNames = Object.getOwnPropertyNames;
var __commonJS = (cb, mod) => function __require() {
  return mod || (0, cb[__getOwnPropNames(cb)[0]])((mod = { exports: {} }).exports, mod), mod.exports;
};
var require_glob = __commonJS({
  "glob.js"(exports2, module2) {
    "use strict";
    async function Glob(source) {
      return source + "?";
    }
    (function(Glob2) {
      Glob2.glob = Glob2;
      function sync(source) {
        return source + "!";
      }
      Glob2.sync = sync;
      let posix;
      (function(posix3) {
        posix3.sep = "/";
      })(posix = Glob2.posix || (Glob2.posix = {}));
    })(Glob || (Glob = {}));
    module2.exports = Glob;
  }
});
var glob = require_glob();
console.log(glob.sync("a"), glob.posix.sep, typeof glob.glob, typeof glob);
glob("z").then((value) => console.log(value));

// The same merge on a class declaration.
class Shape {}
(function(Shape2) {
  Shape2.unit = "u";
})(Shape || (Shape = {}));
console.log(Shape.unit, typeof Shape);

// A variable namespace has no declaration behind it, so its object is created.
var shared;
(function(shared2) {
  shared2.ready = true;
})(shared || (shared = {}));
console.log(shared.ready);
