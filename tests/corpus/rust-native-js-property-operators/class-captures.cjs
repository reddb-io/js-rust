// A class keeps its lexical bindings, not the values they had when it was
// created, and so do the closures made inside its members.
function late() {
  var helper;
  let tag = "a";
  class Early {
    read() {
      return tag + helper() + mark;
    }
  }
  const mark = "?";
  tag = "b";
  helper = () => "!";
  return Early;
}
const Early = late();
console.log(new Early().read());

function parameter(start) {
  class Holder {
    value() {
      return start;
    }
  }
  const holder = new Holder();
  start = start + "-changed";
  return holder.value();
}
console.log(parameter("start"));

function perIteration() {
  const made = [];
  for (let i = 0; i < 3; i = i + 1) {
    let label = "n" + i;
    made.push(
      class {
        id() {
          return label + ":" + i;
        }
      },
    );
  }
  return made;
}
console.log(perIteration().map((Made) => new Made().id()).join(","));

function shared() {
  const made = [];
  for (var i = 0; i < 3; i = i + 1) {
    made.push(
      class {
        id() {
          return i;
        }
      },
    );
  }
  return made;
}
console.log(shared().map((Made) => new Made().id()).join(","));

function selfReference() {
  var Item = class {
    constructor(depth) {
      this.depth = depth;
    }
    later() {
      return () => new Item(this.depth + 10).depth;
    }
  };
  return Item;
}
const Item = selfReference();
console.log(new Item(1).later()());

function derived() {
  var suffix = "one";
  class Base {
    constructor() {
      this.made = suffix;
    }
    now() {
      return suffix;
    }
  }
  suffix = "two";
  class Child extends Base {
    constructor() {
      super();
      this.seen = suffix;
    }
  }
  const child = new Child();
  suffix = "three";
  return child.made + " " + child.seen + " " + child.now();
}
console.log(derived());

function closures() {
  let tag = "a";
  let count = 0;
  class Holder {
    constructor() {
      this.name = "h";
      this.read = () => tag;
    }
    reader() {
      return () => tag;
    }
    nested() {
      return () => () => this.name + tag;
    }
    mixed(prefix) {
      return [1, 2].map((index) => prefix + index + tag + this.name);
    }
    ordinary() {
      return function () {
        return tag + count;
      };
    }
    async later() {
      const read = async () => tag;
      return await read();
    }
    around(change) {
      const read = () => tag;
      const before = read();
      change();
      return before + "/" + read();
    }
    *walk() {
      const read = () => tag;
      yield read();
      yield read();
    }
    get current() {
      const read = () => tag;
      return read();
    }
  }
  class Child extends Holder {
    constructor() {
      super();
      this.own = () => "child " + tag;
    }
    reader() {
      const inherited = super.reader();
      return () => inherited() + "+" + tag;
    }
  }
  return {
    Holder,
    Child,
    set: (value) => {
      tag = value;
      count = count + 1;
    },
  };
}
const made = closures();
const holder = new made.Holder();
const child = new made.Child();
const read = holder.reader();
const deep = holder.nested()();
const plain = holder.ordinary();
const inherited = child.reader();
const steps = holder.walk();
console.log(steps.next().value);
made.set("z");
console.log(holder.read(), read(), deep(), plain(), steps.next().value, holder.current);
console.log(holder.mixed("p").join(" "));
console.log(child.read(), child.own(), inherited());
console.log(holder.around(() => made.set("q")));
holder.later().then((value) => console.log("later", value));
