// @rust-only
// @no-engine
class Stats {
    counts = new Map();
    snapshot() { return Object.fromEntries(this.counts); }
}
const stats = new Stats();
const shared = { n: 7 };
stats.counts.set("home", shared);
stats.counts.set("next", shared);
stats.counts.set(1, "first");
stats.counts.set("1", "last");
stats.counts.set("__proto__", "own");
const key = Symbol("key");
stats.counts.set(key, 42);
const snapshot = stats.snapshot();
stats.counts.clear();
console.log(Object.keys(snapshot).join(","), snapshot.home === snapshot.next);
console.log(snapshot[1], snapshot.__proto__, Object.getOwnPropertySymbols(snapshot).length);
console.log(Object.keys(stats.snapshot()).length);
const numeric = new Map<number, string>();
numeric.set(2, "two");
console.log(JSON.stringify(Object.fromEntries(numeric)));
