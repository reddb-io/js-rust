function f(text) {
  let value = text.split("=")[1];
  value = Number(value);
  return value + 1;
}
console.log(f("a=41"));
function g(options) {
  let port = 80;
  port = String(port);
  let host = "h";
  host = options ? [host] : null;
  return { port, host, n: port.length, m: host && host.length };
}
console.log(JSON.stringify(g(true)));
let size = 3;
size = size + "px";
console.log(size, size.length);
function h(v) {
  let first = 1;
  const later = () => { first = "changed"; };
  if (v) later();
  return typeof first === "string" ? first.toUpperCase() : first + 1;
}
console.log(h(0), h(1));
