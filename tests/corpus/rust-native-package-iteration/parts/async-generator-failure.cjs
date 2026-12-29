async function* numbers(limit) { for (let i = 0; i < limit; i++) yield { n: i }; return "end"; }
async function main() {
  try { await numbers(1).throw(new Error("boom")); } catch (error) { console.log(error.message); }
}
main();
