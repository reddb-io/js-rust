var perf = typeof performance === "object" && performance && typeof performance.now === "function" ? performance : Date;
var hasAbortController = typeof AbortController === "function";
var AC = hasAbortController ? AbortController : class AbortController {
  constructor() { this.signal = new AS(); }
  abort(reason = new Error("This operation was aborted")) { this.signal.reason = this.signal.reason || reason; }
};
var hasAbortSignal = typeof AbortSignal === "function";
var hasACAbortSignal = typeof AC.AbortSignal === "function";
var AS = hasAbortSignal ? AbortSignal : hasACAbortSignal ? AC.AbortController : class AbortSignal {
  constructor() { this.reason = void 0; this.aborted = false; }
};
const now = perf.now();
console.log(typeof now, now >= 0, hasAbortController, hasAbortSignal, hasACAbortSignal);
const controller = new AC();
let seen = [];
controller.signal.addEventListener("abort", () => seen.push("abort"));
console.log(controller.signal.aborted, controller.signal instanceof AS);
controller.abort();
console.log(controller.signal.aborted, seen.join(), controller.signal.reason.name, controller.signal.reason.message);
