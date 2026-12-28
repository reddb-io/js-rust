function* numbers(limit) { for (let i = 0; i < limit; i++) yield { n: i }; return "end"; }
const both = numbers(1);
const r = both.next();
console.log(r.done, r.value.n);
const s = both.next();
console.log(s.done, s.value);
