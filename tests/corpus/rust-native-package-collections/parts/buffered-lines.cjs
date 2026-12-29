function parse(chunks) {
  let length = 0;
  const buffers = [];
  function ondata(b) {
    buffers.push(b);
    length += b.length;
    const buffered = Buffer.concat(buffers, length);
    const end = buffered.indexOf("\r\n\r\n");
    if (end === -1) return null;
    const parts = buffered.slice(0, end).toString("ascii").split("\r\n");
    const first = parts.shift();
    if (!first) return "none";
    const headers = {};
    for (const header of parts) {
      if (!header) continue;
      const colon = header.indexOf(":");
      const key = header.slice(0, colon).toLowerCase();
      const value = header.slice(colon + 1).trimStart();
      const current = headers[key];
      if (typeof current === "string") headers[key] = [current, value];
      else if (Array.isArray(current)) current.push(value);
      else headers[key] = value;
    }
    return { status: +first.split(" ")[1], headers, rest: buffered.slice(end + 4).toString() };
  }
  let result = null;
  for (const chunk of chunks) result = ondata(chunk);
  return result;
}
console.log(JSON.stringify(parse([Buffer.from("HTTP/1.1 200 OK\r\nA: 1\r\nB: x"), Buffer.from("\r\nA: 2\r\na: 3\r\n\r\nbody")])));
console.log(parse([Buffer.from("HTTP")]));
