function f(message, options = true) { return [message, options?.tryNextLink]; }
console.log(f("a")[1], f("b", { tryNextLink: 4 })[1], f("b", false)[1]);
class C { constructor(options = true) { this.x = options?.x; this.y = options.y; } }
console.log(new C({ x: 1, y: 2 }).x, new C().y);
