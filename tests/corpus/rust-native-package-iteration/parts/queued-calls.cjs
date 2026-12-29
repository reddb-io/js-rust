const run = async (fn, resolve, ...args) => { const result = (async () => fn(...args))(); resolve(result); try { await result; } catch {} };
const queue = [];
const enqueue = (fn, resolve, ...args) => { queue.push(run.bind(null, fn, resolve, ...args)); };
const generator = (fn, ...args) => new Promise((resolve) => { enqueue(fn, resolve, ...args); });
generator((a, b) => a + b, 1, 2).then((v) => console.log("sum", v));
generator(() => "none").then((v) => console.log(v));
for (const job of queue) job();
function show() { console.log(this.name, arguments.length, [].slice.call(arguments).join()); }
const list = [1, 2];
show.bind({ name: "a" }, ...list, 3, ...list)(9);
const context = [{ name: "b" }, 5];
show.bind(...context)(6);
