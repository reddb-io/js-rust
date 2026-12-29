let counter = 0;
let label = "start";
let late;
function bump() { counter++; label += "."; return 5; }
const Counter = (() => class {
  constructor() { this.seen = counter + bump() + counter; }
  read() { return counter + bump() + counter; }
  write() { counter = 100; const before = counter; bump(); return before + ":" + counter; }
  step() { counter++; bump(); counter += 10; bump(); return counter; }
  text() { label = "again"; bump(); return label; }
  later() { return late === undefined ? "none" : late.name; }
  loop() { let seen = []; for (let i = 0; i < 3; i++) { bump(); seen.push(counter); } return seen.join(); }
  nested() { const go = () => { counter = 7; bump(); return counter; }; const a = go(); return a + ":" + counter; }
  get now() { bump(); return counter; }
})();
const c = new Counter();
console.log(c.seen, counter);
console.log(c.read(), counter);
console.log(c.write(), counter);
console.log(c.step(), counter);
console.log(c.text(), label);
console.log(c.later());
late = { name: "late" };
console.log(c.later());
console.log(c.loop());
console.log(c.nested(), counter);
console.log(c.now, counter);
