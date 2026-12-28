const emit = console.log.bind(console, "connection");
emit("a", "via");
const e2 = console.log.bind(console);
e2("x", 1, { a: 1 }.a);
const e3 = console.error.bind(null, "err:");
e3("y");
[1, 2].forEach((n) => emit(n));
["p", "q"].forEach(console.log.bind(console, "item"));
