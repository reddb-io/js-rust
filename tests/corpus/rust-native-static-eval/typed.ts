// @rust-only
// @no-engine
export {};
function adjusted(value: number): number {
  const factor = 2;
  return eval("value * factor + 1");
}
function join(prefix: string): string {
  return eval("prefix + ' result'");
}
console.log(adjusted(5), adjusted(9), join("typed"));
function readLive(value: number): number {
  const code = "value + 1";
  value += 3;
  return eval(code);
}
console.log(readLive(3), readLive(5));
const enabled: any = 1;
console.log(enabled && eval("1"));
const values = new Set([1]);
values || 0;
console.log(values.size);
