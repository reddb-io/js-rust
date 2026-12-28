const next = process.nextTick;
next(() => console.log("tick"));
const cwd = process.cwd;
console.log(typeof cwd(), typeof process.emitWarning, typeof process.hrtime, typeof process.memoryUsage);
const proc = process;
console.log(proc.platform === process.platform, typeof proc.env, typeof proc.emitWarning);
function show(p) { console.log(typeof p.cwd(), typeof p.env.PATH, p.argv.length); }
show(process);
