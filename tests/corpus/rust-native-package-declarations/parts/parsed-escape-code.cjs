const END_CODE = 39;
let escapeCode = null;
for (const text of ["\u001b[31m", "\u001b[39m", "none"]) {
  const code = parseFloat(/\d[^m]*/.exec(text.slice(0, 5)));
  escapeCode = code === END_CODE ? null : code;
  console.log(escapeCode, parseInt(/\d+/.exec(text), 10));
}
console.log(parseFloat([1.5, 2]), parseInt(["12", "x"]), parseInt(null), parseFloat(undefined), parseInt({}), parseInt({ toString() { return "42px"; } }), parseFloat({ valueOf() { return 3; }, toString() { return "4.5"; } }), parseInt(true), parseInt([]));
