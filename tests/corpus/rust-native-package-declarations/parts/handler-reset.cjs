function command(yargs2, usage) {
  const self2 = {};
  let handlers = {};
  let aliasMap = {};
  let defaultCommand;
  self2.addHandler = function addHandler(cmd, description, builder, handler) {
    let aliases = [];
    handler = handler || (() => {});
    if (Array.isArray(cmd)) { aliases = cmd.slice(1); cmd = cmd[0]; }
    if (cmd === "$0") { defaultCommand = { original: cmd, handler }; return; }
    aliases.forEach((alias) => { aliasMap[alias] = cmd; });
    handlers[cmd] = { original: cmd, description, handler, builder: builder || {} };
  };
  self2.getCommands = () => Object.keys(handlers).concat(Object.keys(aliasMap));
  self2.runCommand = function runCommand(cmd, argv) {
    const found = handlers[cmd] || handlers[aliasMap[cmd]] || defaultCommand;
    return found.handler(argv, usage);
  };
  self2.cmdToParseOptions = function (text) {
    const extra = text.split(" ");
    const parsed = { cmd: extra.shift(), demanded: [], optional: [] };
    extra.forEach((item, i) => {
      let variadic = false;
      item = item.replace(/\s/g, "");
      if (/\.+[\]>]/.test(item) && i === extra.length - 1) variadic = true;
      if (/^\[/.test(item)) parsed.optional.push({ cmd: item.replace(/[\][<>.]/g, ""), variadic });
      else parsed.demanded.push({ cmd: item.replace(/[\][<>.]/g, ""), variadic });
    });
    return parsed;
  };
  self2.reset = () => { handlers = {}; aliasMap = {}; defaultCommand = undefined; return self2; };
  const frozens = [];
  self2.freeze = () => { frozens.push({ handlers, aliasMap, defaultCommand }); };
  self2.unfreeze = () => { const frozen = frozens.pop(); ({ handlers, aliasMap, defaultCommand } = frozen); };
  return self2;
}
const c = command({}, "usage");
c.addHandler(["build", "b"], "Build", null, (argv, usage) => `${argv.name} ${usage}`);
c.addHandler("$0", "Default", null, () => "default");
console.log(c.getCommands().join(), c.runCommand("b", { name: "n" }), c.runCommand("zz", {}));
console.log(JSON.stringify(c.cmdToParseOptions("run <file> [args..]")));
c.freeze();
console.log(c.reset().getCommands().length);
c.unfreeze();
console.log(c.getCommands().length, Object.keys(c).join());
