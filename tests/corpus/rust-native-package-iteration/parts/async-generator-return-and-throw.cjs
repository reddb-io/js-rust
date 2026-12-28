async function* numbers(limit) {
  try { for (let i = 0; i < limit; i++) { const got = yield { n: i }; if (got) console.log("got", got); } return "end"; }
  finally { console.log("closed"); }
}
async function* words(list) { for (const word of list) yield { n: word.length, word }; }
const pick = (kind) => { if (kind === "n") return numbers(3); return words(["a", "bb"]); };
async function main() {
  const it = pick("n");
  console.log(JSON.stringify(await it.next()), JSON.stringify(await it.next("x")));
  console.log(JSON.stringify(await it.return("early")), JSON.stringify(await it.next()));
  for await (const item of pick("w")) console.log(item.n, item.word);
  for await (const item of pick("n")) { if (item.n === 1) break; }
  const order = [];
  const both = pick("n");
  await Promise.all([both.next().then((r) => order.push("a" + r.value.n)), Promise.resolve().then(() => order.push("tick")), both.next().then((r) => order.push("b" + r.value.n))]);
  console.log(order.join());
  try { await pick("n").throw(new Error("boom")); } catch (error) { console.log(error.message); }
}
main();
