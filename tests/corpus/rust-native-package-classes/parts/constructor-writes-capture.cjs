function scope() {
  let counter = 0;
  let label;
  function bump() { counter++; return 5; }
  class Counter {
    constructor() { counter = 10; this.seen = counter + bump() + counter; }
    write() { counter = 100; const before = counter; bump(); return before + ":" + counter; }
    step() { counter++; bump(); counter += 10; bump(); return counter; }
    text() { label ??= "first"; label += "!"; return label; }
    nested() { const go = () => { counter = 7; bump(); return counter; }; const a = go(); return a + ":" + counter; }
  }
  const c = new Counter();
  console.log(c.seen, counter);
  console.log(c.write(), counter);
  console.log(c.step(), counter);
  console.log(c.text(), label, c.text());
  console.log(c.nested(), counter);
}
scope();
