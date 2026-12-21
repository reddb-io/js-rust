// @rust-only
// @no-engine
class Choice {
  constructor(mode) {
    this.value = "original";
    if (mode === 1) return { value: "replacement" };
    if (mode === 2) return 4;
  }
}
console.log(new Choice(1).value, new Choice(2).value, new Choice(0).value);
class List {
  constructor(...items) {
    this.items = items;
  }
}
console.log(new List().items.length, new List("x", "y").items.length);
function choose(v) {
  choose = function(x) { return x + 2; };
  return choose(v);
}
console.log(choose(1), choose(3));

/** @param {boolean} [flag] */
function inspectFlag(flag) { return [typeof flag, !!flag].join(","); }
function testFlag(bits) { return inspectFlag(bits & 2); }
console.log(testFlag(3), testFlag(0), inspectFlag());

(function () {
  /** @param {boolean} [flag] */
  function readFlag(value, flag) { return typeof flag; }
  function run(mask) { var flag = mask & 1; return readFlag(0, flag); }
  console.log(run(1), run(0), readFlag(0));
})();

/** @param {number} [mask] */
function inspectMask(mask) { return typeof mask; }
console.log(inspectMask(false), inspectMask(1), inspectMask());

/** @param {boolean} mask */
function forward(mask) { return inspectMask(mask); }
console.log(forward(2 | 1), forward(false));

(function () {
    /** @param {string} s
     * @returns {Array} old annotation
     * @returns {string} actual value
     */
    function describe(s) { if (s) return s; return "empty"; }
    console.log(describe("ok"), describe(""));
})();
/** @param {string | Array} key */
function normalized(key) { return String(key); }
/** @param {number[]} indexes */
function readIndex(indexes) { return normalized(indexes[0]); }
console.log(readIndex([2]), normalized("abc"), normalized([3]));
function api() {}
api.bind = function ownBind(x) { return x + 1; };
const own = api["bind"];
console.log(own(41));

class Parent {
  constructor(value) { this.value = value; }
}
class Options extends Parent {
  constructor(...[config]) { super(config?.value ?? "default"); }
}
console.log(new Options().value, new Options({ value: "set" }, 42).value);
class Parts {
  constructor(...[first, , third]) { this.parts = [first, third]; }
}
console.log(new Parts("a", "b", "c").parts.join(","));
class Child extends Options {}
class Grandchild extends Child {}
console.log(new Grandchild({ value: "inherited" }).value, new Grandchild().value);
class More extends List {}
console.log(new More("a", "b", "c").items.join("-"));
