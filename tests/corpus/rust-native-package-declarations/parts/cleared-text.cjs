function f(clear) { let x = "s"; if (clear) x = null; return [x, "t"]; }
console.log(JSON.stringify([f(false), f(true)]));
