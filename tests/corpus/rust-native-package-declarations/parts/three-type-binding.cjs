function g(options) {
  let port = 80;
  port = String(port);
  let host = "h";
  host = options ? [host] : null;
  return { port, host, n: port.length, m: host && host.length };
}
console.log(JSON.stringify(g(true)));
