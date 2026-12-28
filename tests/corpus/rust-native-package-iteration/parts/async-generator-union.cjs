async function* numbers(limit) { for (let i = 0; i < limit; i++) yield { n: i }; return "end"; }
async function* words(list) { for (const word of list) yield { n: word.length, word }; }
const pick = (kind) => { if (kind === "n") return numbers(3); return words(["a", "bb"]); };
async function main() {
  for await (const item of pick("w")) console.log(item.n, item.word);
  const it = pick("n");
  console.log(JSON.stringify(await it.next()));
}
main();
