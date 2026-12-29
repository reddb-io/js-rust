let current = "s";
function reset() { current = null; }
function show(value, more) { return String(value) + more; }
console.log(show(current, 1)); reset(); console.log(show(current, 2));
