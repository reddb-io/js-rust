function f(c) { let a = [1, 2]; if (c) a = null; return (a === null ? "none" : a.length) + " " + JSON.stringify(a) + " " + typeof a + (a ? a.length : 0) + (a == null); }
console.log(f(0), f(1));
let timer = setTimeout(() => {}, 1);
clearTimeout(timer);
timer = null;
console.log(timer, !timer, timer === null);
timer = undefined;
console.log(timer);
