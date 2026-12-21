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
