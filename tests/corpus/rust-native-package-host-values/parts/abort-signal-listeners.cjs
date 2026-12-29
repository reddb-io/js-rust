const log = [];
const controller = new AbortController();
const { signal } = controller;
function first(event) {
  log.push(`first ${event.type} ${event.target === signal} ${this === signal}`);
  signal.removeEventListener("abort", second);
}
function second() { log.push("second"); }
signal.addEventListener("abort", first);
signal.addEventListener("abort", first);
signal.addEventListener("abort", second);
console.log(signal.onabort);
signal.onabort = () => log.push("handler one");
signal.addEventListener("abort", { handleEvent(event) { log.push(`object ${event.type}`); } }, { once: true });
signal.onabort = () => log.push("handler two");
const stop = new AbortController();
signal.addEventListener("abort", () => log.push("stopped"), { signal: stop.signal });
stop.abort();
signal.throwIfAborted();
const joined = AbortSignal.any([signal]);
joined.addEventListener("abort", () => log.push(`joined ${joined.reason} ${signal.aborted}`));
signal.addEventListener("abort", () => log.push(`last ${joined.aborted}`));
controller.abort("why");
controller.abort("again");
console.log(log.join("\n"));
try {
  signal.throwIfAborted();
} catch (error) {
  console.log("threw", error);
}
signal.addEventListener("abort", () => console.log("never"));
const waiting = AbortSignal.timeout(5);
waiting.addEventListener("abort", () => console.log(waiting.aborted, waiting.reason.name));
setTimeout(() => {}, 30);
function useSignal(options) {
  const target = options && options.signal;
  return new Promise((resolve, reject) => {
    if (target) {
      if (target.aborted) return reject(target.reason);
      target.addEventListener("abort", () => reject(target.reason), { once: true });
    }
    setTimeout(resolve, 20, "done");
  });
}
const quick = new AbortController();
useSignal({ signal: quick.signal }).then(console.log, (error) => console.log("rejected", error.name));
useSignal({}).then(console.log);
quick.abort();
