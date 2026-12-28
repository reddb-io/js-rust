function f(text) {
  let [name, value] = text.split("=");
  value = Number(value);
  return [name, value + 1];
}
console.log(JSON.stringify(f("a=41")));
function g(options) {
  let { port, host } = options;
  port = String(port);
  host = host ? [host] : null;
  return { port, host };
}
console.log(JSON.stringify(g({ port: 80, host: "h" })));
let { size, label } = { size: 3, label: "x" };
size = size + "px";
label = 9;
console.log(size, label);
let [first, second = 2] = [1];
second = [second];
const later = () => { first = "changed"; };
later();
console.log(first, JSON.stringify(second));
