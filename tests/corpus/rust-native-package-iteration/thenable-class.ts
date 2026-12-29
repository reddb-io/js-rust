class Box { constructor(readonly v: number) {} then(resolve: (v: number) => void, reject: (e: unknown) => void): void { this.v < 0 ? reject(new Error("neg")) : resolve(this.v * 2); } }
const plain = { value: 3, then(resolve: (v: string) => void) { resolve("plain" + this.value); } };
async function main(): Promise<void> {
  const a = await new Box(4); console.log(a);
  try { console.log(await new Box(-1)); } catch (error) { console.log((error as Error).message); }
  const b = await plain; console.log(b);
}
main();
