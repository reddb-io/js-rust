const os = require("os"); const fs = require("fs"); const util = require("util"); const path = require("path");
const show = (f) => { try { return String(f()); } catch (e) { return e.code || e.message; } };
console.log(show(() => os.constants.signals.SIGINT), show(() => fs.constants.R_OK), show(() => os.EOL.length), show(() => path.delimiter));
console.log(show(() => typeof fs.openAsBlob), show(() => typeof util.parseArgs), show(() => typeof fs.Stats), show(() => typeof os.devNull));
const pick = (ns, key) => ns[key];
console.log(show(() => typeof pick(os, "constants")), show(() => typeof pick(fs, "constants")), show(() => typeof pick(fs, "promises")), show(() => pick(path, "sep")), show(() => typeof pick(util, "types")), show(() => typeof pick(fs, "Stats")), show(() => typeof pick(util, "TextEncoder")));
