function argsert(arg1, arg2, arg3) {
  function parseArgs() {
    return typeof arg1 === "object" ? [{ demanded: [], optional: [] }, arg1, arg2] : [{ demanded: ["a"], optional: ["b"] }, arg2, arg3];
  }
  const [parsed, callerArguments, _length] = parseArgs();
  const args = [].slice.call(callerArguments);
  while (args.length && args[args.length - 1] === void 0) args.pop();
  const length = _length || args.length;
  if (length < parsed.demanded.length) return "few";
  const total = parsed.demanded.length + parsed.optional.length;
  if (length > total) return "many";
  parsed.demanded.forEach((demanded) => console.log(demanded, args.shift()));
  return length;
}
console.log(argsert("x", [1, 2], 2), argsert([undefined], 0), argsert("x", { length: 1, 0: "z" }), argsert("x", []));
