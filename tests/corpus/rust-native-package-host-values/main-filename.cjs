function mainFilename(_require) {
  _require = _require || require;
  var main = _require.main;
  if (main && isIISNode(main)) return handle(main);
  else return main ? main.filename : process.cwd();
}
function isIISNode(main) { return /\\iisnode\\/.test(main.filename); }
function handle(main) { return !main.children.length ? main.filename : main.children[0].filename; }
console.log(mainFilename().split("/").pop(), mainFilename(require).split("/").pop());
function Yargs(processArgs = [], cwd = process.cwd(), parentRequire = require) {
  const self = {};
  self.main = () => mainFilename(parentRequire).split("/").pop();
  self.args = processArgs;
  return self;
}
console.log(Yargs(["a"]).main(), Yargs([], "/", require).main(), Yargs(["b"]).args.join());
function whichModule(exported) {
  for (var i = 0, files = Object.keys(require.cache), mod; i < files.length; i++) {
    mod = require.cache[files[i]];
    if (mod.exports === exported) return mod;
  }
  return null;
}
console.log(whichModule({}) === null, typeof require, typeof require.resolve);
function resolve(name) {
  let found = null;
  try { found = require.resolve(name); } catch (err) { console.log(err.code); }
  return found;
}
console.log(resolve("fs"), resolve("definitely-missing-module"));
