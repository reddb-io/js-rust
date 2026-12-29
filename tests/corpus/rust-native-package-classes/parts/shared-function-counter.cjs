function scope() {
  let counter = 0;
  function bump() { counter++; return 5; }
  class Counter {
    constructor() { this.seen = counter + bump() + counter; }
    read() { return counter + bump() + counter; }
    async wait() { const first = counter; await null; bump(); return first + ":" + counter; }
    *each() { yield counter; bump(); yield counter; }
    now() { bump(); return [1, 2].map((n) => { bump(); return n + counter; }).join(); }
  }
  const c = new Counter();
  console.log(c.seen, counter);
  console.log(c.read(), counter);
  console.log([...c.each()].join(), counter);
  console.log(c.now(), counter);
  c.wait().then((value) => console.log(value, counter));
}
scope();
