// @rust-only
// @no-engine
// An AsyncLocalStorage held in an erased value keeps its context.
import { AsyncLocalStorage } from "node:async_hooks";

const holder: any = {};
holder.als = new AsyncLocalStorage<{ id: number }>();

function read(owner: any) {
  return owner.als.getStore();
}

console.log(read(holder));
console.log(holder.als.run({ id: 1 }, (a: number, b: number) => read(holder).id + a + b, 2, 3), read(holder));
console.log(typeof holder.als, holder.als.run({ id: 9 }, () => holder.als.exit(() => typeof read(holder))));
function enter(owner: any) {
  owner.als.enterWith({ id: 7 });
  return owner.als.getStore().id;
}
console.log(enter(holder));
const erased: unknown = [new AsyncLocalStorage<string>(), () => holder];
console.log(Array.isArray(erased), typeof erased);
