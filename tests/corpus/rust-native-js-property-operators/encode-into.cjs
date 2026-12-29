// @rust-only
// @no-engine
// encodeInto writes whole code points and counts UTF-16 units and bytes.
const encoder = new TextEncoder();
function fill(text, size) {
  const target = new Uint8Array(size);
  const { read, written } = encoder.encodeInto(text, target);
  return [read, written, target.join("-")].join(" ");
}
console.log(fill("hello", 8));
console.log(fill("héllo", 2));
console.log(fill("a😀b", 4));
console.log(fill("a😀b", 8));
const window = new Uint8Array(6);
const result = new TextEncoder().encodeInto("ab", window.subarray(3));
console.log(result.read, result.written, window.join());
const erased = [new TextEncoder()][0];
console.log(erased.encodeInto("é", new Uint8Array(4)).written);
