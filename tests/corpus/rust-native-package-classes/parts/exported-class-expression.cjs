var E, box = {};
(() => {
  E = class _E extends Error {
    constructor(message, next = true) { super(message); this.next = next; Object.setPrototypeOf(this, _E.prototype); }
  };
})();
box["E"] = E;
(() => {
  var E2 = box["E"];
  var M = class _M extends E {
    constructor(message, next = true) { super(message, next); Object.setPrototypeOf(this, _M.prototype); }
  };
  box["M"] = M;
})();
var M2 = box["M"];
var e = new M2("x");
console.log(e.message, e.next, e instanceof E, e instanceof M2);
