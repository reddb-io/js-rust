#!/usr/bin/env node
/* Record what each builtin module of the pinned Node release exports. The Rust
 * compiler uses the names to give a module object every member Node has: a
 * member without a native implementation refuses at runtime instead of reading
 * `undefined`. Constant members carry their value. The generated files are
 * checked in; normal builds do not run this script. */
import { readFileSync, writeFileSync } from "node:fs";
import { builtinModules, createRequire } from "node:module";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const pinnedNodeVersion = readFileSync(resolve(root, ".node-version"), "utf8").trim();
if (process.versions.node !== pinnedNodeVersion) {
  throw new Error(`module exports must be recorded with the pinned Node ${pinnedNodeVersion} (got ${process.version})`);
}
if (process.platform !== "linux") throw new Error("platform constants are recorded on Linux");

const require = createRequire(import.meta.url);
// The process, console and buffer objects have their own native owners.
const excluded = new Set(["buffer", "console", "inspector/promises", "process", "sys"]);
const modules = [...new Set(builtinModules.filter((name) => !name.startsWith("_")))]
  .map((name) => name.replace(/^node:/, ""))
  .filter((name) => !excluded.has(name) && !["sea", "test", "test/reporters"].includes(name))
  .sort();

/** Constant objects, and the sections whose values depend on the platform. */
const objects = {
  constants: { platform: true },
  crypto: { members: ["constants"] },
  dns: { platform: true },
  "dns/promises": {},
  events: {},
  fs: { members: ["constants"] },
  http: { members: ["STATUS_CODES"] },
  os: { members: ["constants"] },
  perf_hooks: { members: ["constants"] },
  punycode: {},
  sqlite: { members: ["constants"] },
  tls: {},
  worker_threads: {},
  zlib: { members: ["codes"] },
};
const platformObjects = new Set(["fs.constants", "os.constants"]);

const names = [];
const sections = [];
function scalar(value) {
  if (value === undefined) return "~undefined";
  if (value === null) return "~null";
  if (typeof value === "number") return `#${value}`;
  if (typeof value === "boolean") return `!${value}`;
  if (typeof value === "string" && !/[\r\n]/.test(value)) return `"${value}`;
  return undefined;
}
function section(path, object, keys, platform) {
  const lines = [];
  const nested = [];
  for (const key of keys) {
    const value = object[key];
    const text = scalar(value);
    if (text !== undefined) lines.push(`${key}=${text}`);
    else if (typeof value === "object") {
      lines.push(`${key}={`);
      nested.push([`${path}.${key}`, value]);
    }
  }
  const flags = `${Object.getPrototypeOf(object) === null ? " null" : ""}${platform ? " linux" : ""}`;
  sections.push(`[${path}]${flags}\n${lines.join("\n")}\n`);
  for (const [nestedPath, value] of nested) {
    section(nestedPath, value, Object.keys(value), platform || platformObjects.has(nestedPath));
  }
}

for (const module of modules) {
  const exports = require(`node:${module}`);
  const ignored = typeof exports === "function" ? ["length", "name", "prototype", "arguments", "caller"] : [];
  const members = Object.getOwnPropertyNames(exports).filter((name) => !ignored.includes(name));
  names.push([
    module,
    members
      .map((name) => {
        const hidden = Object.prototype.propertyIsEnumerable.call(exports, name) ? "" : "-";
        return `${hidden}${name}${typeof exports[name] === "function" ? "" : "="}`;
      })
      .join(" "),
  ]);
  const described = objects[module];
  const keys = members.filter((name) => {
    if (typeof exports[name] === "function") return false;
    if (scalar(exports[name]) !== undefined) return described !== undefined || exports[name] === undefined;
    return described?.members?.includes(name) ?? false;
  });
  // Line endings, separators and zlib's flat constants are computed natively.
  const recorded = keys.filter((name) => module !== "zlib" || name === "codes");
  const computed = module === "os" ? ["EOL", "devNull"] : [];
  const kept = recorded.filter((name) => !computed.includes(name));
  if (kept.length > 0) section(module, exports, kept, described?.platform ?? false);
}

// Host objects that programs also reach as values. The members of
// \`performance\` live on its prototypes.
const hostMember = (owner, object, name) => {
  const enumerable = Object.getOwnPropertyDescriptor(owner, name).enumerable ? "" : "-";
  return `${enumerable}${name}${typeof object[name] === "function" ? "" : "="}`;
};
names.push(["process", Object.getOwnPropertyNames(process).map((name) => hostMember(process, process, name)).join(" ")]);
const inherited = new Map();
for (let owner = performance; owner !== Object.prototype; owner = Object.getPrototypeOf(owner)) {
  for (const name of Object.getOwnPropertyNames(owner)) {
    if (name !== "constructor" && !inherited.has(name)) inherited.set(name, hostMember(owner, performance, name).replace(/^-?/, "-"));
  }
}
names.push(["performance", [...inherited.values()].join(" ")]);

const rust = `//! Generated by scripts/gen-node-module-exports.mjs from Node ${pinnedNodeVersion}.
//! A trailing \`=\` marks a member that is not a function and a leading \`-\`
//! one that is not enumerable.
pub(super) const EXPORTS: &[(&str, &str)] = &[
${names.map(([module, members]) => `    (\n        "${module}",\n        "${members}",\n    ),`).join("\n")}
];
`;
writeFileSync(resolve(root, "packages/compiler-rust/src/builtins/node_exports.rs"), rust);
writeFileSync(resolve(root, "packages/compiler-rust/src/builtins/node_values.txt"), `${sections.join("\n")}`);
console.log(`recorded ${names.length} modules and ${sections.length} constant objects`);
