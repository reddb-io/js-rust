function read(text) {
  let result = {};
  try {
    result = JSON.parse(text);
  } catch (err) {
    if (err instanceof SyntaxError) {
      err.message = "syntax error in " + text;
    }
    if (err.code === "ENOENT") result = {};
    else throw err;
  }
  return result;
}
console.log(JSON.stringify(read('{"a":1}')));
try { read("{x"); } catch (error) { console.log(error.name, error.message, error instanceof SyntaxError, String(error)); }
try { throw new TypeError("a"); } catch (err) { if (err instanceof TypeError) { err.message += "!"; err.name = "Renamed"; err.extra = 1; } console.log(String(err), err.extra); }
