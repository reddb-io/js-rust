async function main() {
  const text = await require("fs").promises.readFile(__filename, "utf8");
  console.log(text.length > 10, typeof require("node:fs").promises.stat);
  const { promises } = require("fs");
  console.log((await promises.stat(__filename)).isFile());
  const fs = require("fs"); console.log((await fs.promises.stat(__filename)).isFile());
  console.log(require("path").posix.join("a", "b"), require("path").sep, require("os").constants.signals.SIGINT, require("util").types.isDate(new Date()));
}
main();
