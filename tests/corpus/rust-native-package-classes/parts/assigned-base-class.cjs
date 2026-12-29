var box = {};
var A;
(() => { A = class { constructor(config) { this.config = config; } }; })();
class B extends A { constructor(...[c]) { super(c); this.ready = true; } }
box["B"] = B;
var B2 = box["B"];
console.log(new B2({ q: 1 }).config.q);
