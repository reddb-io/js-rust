function attach(p) {
  p.on("exit", (code) => console.log("exit", code, p.exitCode));
  p.once("exit", () => console.log("exit once"));
  return p;
}
console.log(attach(process) === process);
const { hrtime, uptime, cwd } = process;
console.log(hrtime().length, typeof hrtime.bigint(), typeof uptime(), cwd() === process.cwd());
const proc = process;
console.log(Object.keys(proc).slice(0, 5).join(), "emitWarning" in proc, proc.argv.length, proc.execArgv.length, proc.domain, proc.stdout === process.stdout);
proc.exitCode = 3;
console.log(proc.exitCode, process.nextTick.name, cwd.name);
const perf = performance;
console.log(typeof perf.now(), perf.timeOrigin <= Date.now(), typeof perf.mark, Object.keys(perf).length, perf === globalThis.performance);
const clone = structuredClone;
const copies = [{ a: 1 }].map((item) => clone(item));
console.log(copies[0].a, globalThis.AbortController === AbortController, AbortController.name);
const { AbortController: Controller } = globalThis;
const controller = new Controller();
controller.abort();
console.log(controller.signal.aborted, controller instanceof AbortController, controller.constructor === undefined);
