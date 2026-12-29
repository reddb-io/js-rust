var E;
(() => {
  E = class _E extends Error {
    name = "E";
    constructor(message, next = true) { super(message); this.next = next; Object.setPrototypeOf(this, _E.prototype); }
  };
})();
var box = {}; box["E"] = E;
var E2 = box["E"];
var e = new E2("x");
console.log(e.message, e.next, e instanceof E, e.name);
