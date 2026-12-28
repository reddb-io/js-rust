function index(text) {
  if (!text) return undefined;
  const ranges = new Map([["a", [0, text.length]]]);
  return {
    block(id) { return ranges.get(id); },
    resource: (id) => (id ? { id, range: ranges.get(id) } : undefined),
    count: 2,
  };
}
function block(text, id) { return index(text)?.block(id); }
function resource(text, id) { return index(text)?.resource(id); }
console.log(JSON.stringify(block("xyz", "a")), block("", "a"), block("xyz", "b"));
console.log(JSON.stringify(resource("xyz", "a")), resource("", "a"), resource("xyz", ""));
console.log(index("q")?.count, index("")?.count);
