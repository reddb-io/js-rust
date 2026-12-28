class Size { constructor(n) { this.n = n; } toString() { return this.n + "px"; } }
const box = { toString: () => "7.5em" };
console.log(parseInt(new Size(12)), parseFloat(box), parseFloat([1.5, 2]), parseInt(["12", "x"], 10), parseInt([]), parseInt({}));
console.log(parseInt(new Date(0)), parseFloat(new Map()), parseInt(() => 1), Number.parseInt(new Size(9), 16), parseInt("0x1f"), parseInt(null, 36));
const m = "a 42".match(/\d+/);
console.log(parseInt(m), parseFloat(/x/.exec("y")));
try { parseInt({ toString() { throw new Error("hook"); } }); } catch (error) { console.log(error.message); }
try { parseInt({ toString() { return {}; }, valueOf() { return {}; } }); } catch (error) { console.log(error.name); }
console.log(parseInt({ toString: null, valueOf() { return "3"; } }));
