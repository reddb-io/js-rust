async function* numbers(limit: number) { for (let i = 0; i < limit; i++) yield { n: i }; return "end"; }
async function main() {
  const both = numbers(1);
  const r = await both.next();
  if (!r.done) console.log(r.done, r.value.n);
  const s = await both.next();
  console.log(s.done, s.value);
}
main();
export {};
