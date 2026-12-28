var box = {};
class A { constructor(config) { this.config = config; } }
(() => { var B = class extends A { constructor(...[c]) { super(c); this.ready = true; } }; box["B"] = B; })();
var B2 = box["B"];
console.log(new B2({ q: 1 }).config.q);
