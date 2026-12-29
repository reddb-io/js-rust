// @rust-only
// @no-engine
export {};

async function folded(): Promise<number> {
  if (true) return 2;
  return await Promise.resolve(1);
}

async function conditional(flag: boolean): Promise<number> {
  if (flag) return 2;
  return await Promise.resolve(1);
}

async function argument(): Promise<number> {
  return Math.max(await Promise.resolve(1), 1);
}

async function cleanup(): Promise<number> {
  try { return await Promise.resolve(1); }
  finally { console.log('cleanup'); }
}

async function branching(): Promise<number> {
  try {
    const value = await Promise.resolve(1);
    if (value) return value;
    return 0;
  } catch { return 7; }
}

async function repeated(): Promise<number> {
  try {
    const value = await Promise.resolve(1);
    return await Promise.resolve(value);
  } catch (error) { return 7; }
}

async function protectedReturn(): Promise<number> {
  try {
    const value = await Promise.resolve(1);
    return await Promise.resolve(value);
  } catch { return 7; }
  finally { console.log('cleanup'); }
}

async function write(object: { value: number }): Promise<number> {
  const value = await Promise.resolve(1);
  object['value'] = value;
  return value;
}

const increment = async (): Promise<number> => (await Promise.resolve(1)) + 1;
async function forward(): Promise<number> { return Promise.resolve(1); }

async function run() {
  console.log(await folded());
  console.log(await conditional(true));
  console.log(await conditional(false));
  console.log(await argument());
  console.log(await cleanup());
  console.log(await branching());
  console.log(await repeated());
  console.log(await protectedReturn());
  console.log(await write({ value: 2 }));
  console.log(await increment());
  console.log(await forward());
}
run();
