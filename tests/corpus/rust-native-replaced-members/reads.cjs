// Replaced members read before, inside and after functions, through other modules' names and by destructuring.
const os = require("os"), fs = require("fs"), util = require("util"), cp = require("child_process"), crypto = require("crypto");
function host() { return os.hostname(); }
const before = host(); os.hostname = () => "patched"; console.log(host(), before === "patched", require("os").hostname());
const { hostname } = require("os"); os.hostname = () => "again"; console.log(hostname(), os.hostname(), os["hostname"]());
fs.extra = 5; console.log(fs.extra, "extra" in fs, Object.keys(fs).includes("extra"));
const readFileSync = fs.readFileSync; fs.readFileSync = function (path, ...rest) { return path === "virtual" ? "V" : readFileSync.call(this, path, ...rest); };
console.log(fs.readFileSync("virtual"), fs.readFileSync(__filename, "utf8").length > 10, typeof fs.readFileSync, fs.readFileSync.length);
const format = util.format; util.format = (...a) => "<" + format(...a) + ">"; console.log(util.format("%s-%d", "a", 1), format("%j", { a: 1 }));
const hash = crypto.createHash; crypto.createHash = (n) => hash(n === "md4" ? "sha256" : n); console.log(crypto.createHash("md4").update("x").digest("hex").slice(0, 8));
const spawn = cp.execFileSync; cp.execFileSync = (...a) => "ran " + String(spawn(...a)).trim(); console.log(cp.execFileSync("echo", ["hi"]));
const warn = process.emitWarning; let seen = []; process.emitWarning = (w) => { seen.push(String(w)); }; process.emitWarning("careful"); console.log(seen); process.emitWarning = warn;
const uptime = process.uptime; process.uptime = () => 12; console.log(process.uptime(), uptime() < 12);
process.exitCode = 3;
