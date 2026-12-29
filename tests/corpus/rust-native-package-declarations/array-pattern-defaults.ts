const [a = 1, b = "s"]: [number?, string?] = [];
const [c, d = 4] = [2];
console.log(a + 1, b.length, c, d + 1);
export function f(): number { return a + d; }
console.log(f());
