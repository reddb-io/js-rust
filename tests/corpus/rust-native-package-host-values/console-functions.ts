const log = console.log;
log("a", 1, true);
["p", "q"].forEach((item) => log(item));
type Sink = (line: string) => void;
function run(sink: Sink) { sink("one"); }
run(console.log);
const wide: (...args: unknown[]) => void = console.log;
wide("x", 2, false);
const pair: (a: string, b: number) => void = console.log;
pair("pair", 7);
interface Logger { log(message: string, extra?: number): void }
const logger: Logger = { log: console.log };
logger.log("m", 3);
logger.log("m");
const viaConsole: Logger = console;
viaConsole.log("n", 4);
console.log(log === console.log);
Promise.resolve("later").then(console.log);
[3, 4].forEach(console.log);
