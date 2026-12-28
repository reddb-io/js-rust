'use strict'
// Code after a `try` whose every path leaves the function.
async function run(command, log) {
  const lock = { async release() { log.push('release'); }, async read() { return 'reader'; } };
  try {
    await execute(command);
    const counters = await count(command);
    return { counters, lock: await lock.read(), perf: typeof counters === 'object' ? counters.total : void 0 };
  } catch (error) {
    await lock.release();
    throw error;
  } finally {
    await log.push('cleanup');
  }
  async function execute(name) {
    try {
      return await new Promise((resolve, reject) => setTimeout(() => (name === 'bad' ? reject(new Error('failed ' + name)) : resolve(name)), 1));
    } catch (error) {
      log.push(error.message);
      throw error;
    }
  }
  async function count(name) { return { total: name.length }; }
}
async function main() {
  for (const command of ['good', 'bad']) {
    const log = [];
    try {
      console.log(await run(command, log), log);
    } catch (error) {
      console.log(error.message, log);
    }
  }
}
main();
