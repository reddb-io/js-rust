// @rust-only
// @no-engine
"use strict";

class Status {
  get message() { return "ok"; }
}

Object.defineProperty(Status.prototype, "message", { enumerable: true });
Object.defineProperty(Status.prototype, "OPEN", { value: 1, enumerable: true });
for (const key of ["ready", "closed"]) {
  Object.defineProperty(Status.prototype, key, {
    get() { return key; },
    set(value) { console.log(value); },
    enumerable: true
  });
}
const data = Object.getOwnPropertyDescriptor(Status.prototype, "OPEN");
const accessor = Object.getOwnPropertyDescriptor(Status.prototype, "ready");
console.log(data.value, data.enumerable, data.writable, data.configurable);
console.log(typeof accessor.get, typeof accessor.set, accessor.enumerable);
console.log(new Status().message);
