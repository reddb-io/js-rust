const log = console.log;
log("a", 1, true);
log("%s-%d", "x", 4);
log();
const { error, warn: w } = console;
error("e", 1);
w("w", 2);
["p", "q"].forEach(console.log);
function run(sink) { sink("one", "two", 3); }
run(console.log);
run(console.error);
const holder = { out: console.log, level: 1 };
holder.out("held", 5);
console.log(log === console.log, holder.out === console.log, typeof log, log.name);
log.call(null, "called", 1);
log.apply(console, ["applied", 2]);
Promise.resolve("later").then(console.log);
