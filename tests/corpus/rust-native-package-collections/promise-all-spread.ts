async function main() {
  const tasks: Promise<number>[] = [Promise.resolve(1), Promise.resolve(2)];
  const extra = Promise.resolve(3);
  console.log((await Promise.all([...tasks, extra])).join());
  const set = new Set<Promise<string>>([Promise.resolve("x"), Promise.resolve("y")]);
  console.log((await Promise.all([...set])).join("+"));
  try { await Promise.all([...tasks, Promise.reject(new Error("no"))]); } catch (error) { console.log((error as Error).message); }
}
main();
