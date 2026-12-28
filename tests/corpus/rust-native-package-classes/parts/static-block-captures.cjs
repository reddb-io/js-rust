function make(label) {
  let count = 0;
  const Made = class {
    static total = count;
    static { count++; this.label = label + count; const read = () => this.label; console.log(read(), this.total); }
    static { count += 10; }
    show() { return label + ":" + count; }
  };
  return Made;
}
var A = make("a"), B = make("b");
console.log(A.label, B.label, new A().show(), new B().show(), A === B);
let Named;
Named = class Inner { static { console.log("inner", this === Inner, typeof Inner); } };
var list = [class { static { console.log("listed"); } }];
console.log(list.length, typeof Named);
