class E extends Error { constructor(m) { super(m); Object.setPrototypeOf(this, E.prototype); } }
const e = new E("a"); console.log(e.message, e instanceof E);
class P { constructor() { Object.setPrototypeOf(this, P.prototype); this.x = 1; } hi() { return "hi" + this.x; } }
console.log(new P().hi());
class T extends Error { constructor(m) { super(m); Object.setPrototypeOf(this, new.target.prototype); } }
console.log(new T("t").message);
