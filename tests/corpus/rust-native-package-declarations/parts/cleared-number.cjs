function f(clear) { let x = 1; if (clear) x = undefined; return { x }; }
console.log(JSON.stringify([f(false), f(true)]));
