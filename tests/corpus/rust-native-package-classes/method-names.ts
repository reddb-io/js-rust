class Odd { "a:b"(): number { return 1; } get "p:q"(): string { return "four"; } "x.y"(n: number): number { return n * 2; } plain = 3; get size() { return 7; } }
const odd = new Odd();
console.log(odd["a:b"](), odd["p:q"], odd["x.y"](4), odd["plain"], odd["size"]);
const text: string = odd["p:q"]; console.log(text.length);
const method = odd["x.y"]; console.log(typeof method, method(5));
