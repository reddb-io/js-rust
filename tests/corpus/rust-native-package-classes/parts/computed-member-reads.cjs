class Service { constructor(n) { this.n = n; } start(a) { return "started " + this.n + a; } stop() { return "stopped " + this.n; } get state() { return "ok" + this.n; } static make(n) { return new Service(n); } }
class Other { start() { return "other"; } }
const dispatch = (target, name, ...args) => target[name](...args);
const read = (target, name) => target[name];
const targets = [new Service(1), new Other()];
for (const t of targets) console.log(dispatch(t, "start", "!"));
console.log(dispatch(targets[0], "stop"), read(targets[0], "state"));
const commands = { up: "start", down: "stop" };
for (const key of Object.keys(commands)) console.log(key, dispatch(targets[0], commands[key], "?"));
try { dispatch(targets[1], "stop"); } catch (e) { console.log(e instanceof TypeError); }
const registry = { Service }; console.log(dispatch(registry["Service"], "make", 7).n);
