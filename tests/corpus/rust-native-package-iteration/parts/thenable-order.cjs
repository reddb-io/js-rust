const log = (...a) => console.log(...a);
const thenable = (v) => { const o = {}; o.then = (resolve, reject) => { log("then", String(v)); v instanceof Error ? reject(v) : resolve(v); }; return o; };
const bag = (name, get) => Object.defineProperty({}, name, { get });
async function a(x) { return x; }
async function b(x) { try { return await x; } catch (e) { return "caught " + e.message; } }
async function main() {
  log(await a(thenable("one")));
  log(await b(thenable(new Error("two"))));
  log(await Promise.resolve(thenable("three")));
  log(await new Promise((resolve) => resolve(thenable("four"))));
  log(await Promise.resolve(1).then(() => thenable("five")));
  log(await Promise.resolve("six").finally(() => thenable("ignored")));
  try { await a(bag("then", () => { throw new Error("getter"); })); } catch (e) { log(e.message); }
  try { await a(bag("then", () => () => { throw new Error("thrower"); })); } catch (e) { log(e.message); }
  log(JSON.stringify(await a({ then: 1 })));
  const order = [];
  a(Promise.resolve("p")).then(() => order.push("adopted"));
  a(thenable("q")).then(() => order.push("thenable"));
  Promise.resolve().then(() => order.push(1)).then(() => order.push(2)).then(() => order.push(3)).then(() => order.push(4));
  await new Promise((r) => setTimeout(r, 5));
  log(order.join());
}
main();
