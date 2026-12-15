// Run the seven original application entries serially through the hard limiter.
// node tests/dogfood/native-crates.mjs <compiler> <manifest.json> <output-dir> <bun> [--raffel-json] [targets...]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { closeSync, mkdirSync, openSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [compiler, manifest, output, bun, ...args] = process.argv.slice(2);
const raffelJson = args.includes("--raffel-json");
const only = args.filter(arg => arg !== "--raffel-json");
assert.ok(bun, "Pass compiler, original-survey manifest, output directory and Bun path");
assert.equal(process.versions.node.split(".")[0], "24", "Use Node 24 as the reference");
const tools = dirname(fileURLToPath(import.meta.url));
const limiter = resolve(tools, "../../scripts/run-resource-limited.mjs");
const order = ["redskilled", "red-skills-release", "rsp", "brain", "red-dev", "raffel", "recker"];
const targets = only.length ? only : order;
const entries = JSON.parse(readFileSync(manifest, "utf8").replace(/^\uFEFF/, "")).entries;
const directory = resolve(output);
const driver = realpathSync(compiler);
mkdirSync(directory, { recursive: true });
const results = [];

function run(name, phase, args) {
  const path = join(directory, name + "." + phase + ".log");
  const start = performance.now();
  const fd = openSync(path, "w");
  try {
    const child = spawnSync(process.execPath, [limiter, "--", ...args], {
      stdio: ["ignore", fd, fd], windowsHide: true,
      env: { ...process.env, JS_RUST_TRACE_PHASES: "1", JS_RUST_LIMIT_MEMORY: "4G", CARGO_BUILD_JOBS: "1" },
    });
    if (child.error) throw child.error;
    return { code: child.status, signal: child.signal, seconds: Math.round((performance.now() - start) / 10) / 100, path };
  } finally {
    closeSync(fd);
  }
}

function check(name) {
  assert.ok(order.includes(name), "Unknown target " + name);
  const candidates = entries.filter(entry => entry.scope === "application-entry" && entry.name.startsWith(name + "-01-"));
  assert.equal(candidates.length, 1, "Expected exactly one application entry for " + name);
  const { input, project } = candidates[0];
  const root = dirname(project);
  const exe = join(directory, name + (process.platform === "win32" ? ".exe" : ""));
  const embedded = name === "raffel" && raffelJson;
  const options = embedded ? ["--env-default", "LOG_FORMAT=json"] : [];
  const build = run(name, "build", [driver, "build", input, "--project", project, "--no-engine", "--crate-bytes", "2300000", ...options, "--out", exe]);
  if (embedded) build.envDefaults = { LOG_FORMAT: "json" };
  const log = readFileSync(build.path, "utf8");
  const packages = log.match(/js-rust: crates built=(\d+) fresh=(\d+)/);
  const peak = log.match(/Windows job peak ([\d.]+) MiB \/ 4096\.0 MiB/);
  build.peakMiB = peak ? Number(peak[1]) : null;
  if (packages) Object.assign(build, { built: Number(packages[1]), fresh: Number(packages[2]) });
  if (build.code !== 0) return { name, build, ok: false };
  assert.ok(packages, "Missing crate counters in " + build.path);
  if (process.platform === "win32") assert.ok(peak && build.peakMiB <= 4096, "Invalid job measurement in " + build.path);
  const metadata = JSON.parse(log.split(/\r?\n/).find(line => line.startsWith("{") && line.includes('"binaryPath"')));
  assert.equal(metadata.engine, "none");
  assert.equal(metadata.externalFfi, false);
  assert.equal(metadata.semanticDiagnosticsAccepted, false);
  const workspace = resolve(root, "../..");
  const [script, ...argv] = ({
    "red-skills-release": ["release-cli-native.mjs", workspace, exe],
    "red-dev": ["red-dev-native.mjs", root, exe, bun],
    raffel: ["recker-native.mjs", root, exe, "--raffel"],
    recker: ["recker-native.mjs", root, exe],
  })[name] ?? ["red-skills-cli-native.mjs", workspace, name, exe];
  const compare = run(name, "compare", [process.execPath, join(tools, script), ...argv]);
  if (embedded) {
    const stdio = run(name, "stdio", [process.execPath, join(tools, "raffel-stdio.mjs"), root, exe, "--sweep", "--embedded-json"]);
    return { name, build, compare, stdio, ok: compare.code === 0 && stdio.code === 0 };
  }
  return { name, build, compare, ok: compare.code === 0 };
}

for (const name of targets) {
  let result;
  try {
    result = check(name);
  } catch (error) {
    result = { name, ok: false, error: error.message };
  }
  console.log(JSON.stringify(result));
  results.push(result);
  writeFileSync(join(directory, "native-crates.json"), JSON.stringify(results, null, 2) + "\n");
  if (!result.ok) process.exitCode = 1;
}
