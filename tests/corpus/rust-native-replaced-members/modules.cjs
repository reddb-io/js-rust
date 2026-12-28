// Functions of built-in modules that a program replaces.
const fs = require("fs"); const path = require("path");
const own = fs.existsSync; let calls = 0;
fs.existsSync = function (p) { calls++; return own.call(fs, p); };
const again = require("fs");
console.log(fs.existsSync("/"), again.existsSync("/nope"), require("fs").existsSync("/"), calls, fs.existsSync === own);
const { existsSync } = require("fs"); existsSync("/"); console.log(calls);
const join = path.join; path.join = (...a) => "J:" + join(...a); console.log(path.join("a", "b"), join("a", "b"));
fs.close = (function (close) { function c(fd, cb) { return close.call(fs, fd, function (e) { console.log("closed", e); cb(e); }); } return c; })(fs.close);
fs.close(fs.openSync(__filename, "r"), (e) => console.log("done", e));
