// Run with Node 24 after installing the consumer dependencies and compiling
// apps/release/src/cli.ts with --no-engine. The six quick cases run first.
// node tests/dogfood/release-cli-native.mjs <redskilled-checkout> <native-binary> [--quick]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { realpathSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";

const { values, positionals } = parseArgs({
  options: { quick: { type: "boolean" } },
  allowPositionals: true,
});
assert.equal(positionals.length, 2, "Pass the redskilled checkout and the compiled release binary");
assert.equal(process.versions.node.split(".")[0], "24", "Use Node 24 as the reference runtime");
const cwd = realpathSync(join(positionals[0], "apps/release"));
const binary = realpathSync(positionals[1]);

// The original CLI runs only when import.meta.url === "file://" + process.argv[1].
// Windows passes a drive path with backslashes and even POSIX paths can contain
// spaces. Supply the URL spelling of argv[1] so the entry guard runs on Node.
// All actual command arguments remain untouched. Resolve tsx from the consumer.
const launcher = `
  import { pathToFileURL } from "node:url";
  const entry = pathToFileURL("./src/cli.ts");
  process.argv[1] = entry.href.slice("file://".length);
  await import(entry.href);
`;
const oracle = ["--import", "tsx", "--input-type=module", "-e", launcher, "--", "cli"];
const env = { ...process.env, TSX_DISABLE_CACHE: "1" };
for (const key of Object.keys(env)) {
  if (/^(GITHUB_|GH_|RED_BUILD_|NODE_OPTIONS$|JS_RUST_TRACE_)/i.test(key)) delete env[key];
}

// Only local reads and argument validation. Exclude run and watch, which use GitHub.
// Running from apps/release exercises the missing .changeset directory as well
// as the repository's real queue when --root ../.. is passed.
const cases = [
  [0, "--help"],
  [0, "--version"],
  [0, "status", "--root", "."],
  [0, "status", "--root", ".", "--scheme", "calver"],
  [1, "unknown"],
  [1, "--bogus"],
  [0],
  [0, "help"],
  [0, "-h"],
  [0, "version"],
  [0, "-v"],
  [0, "status", "--help"],
  [0, "status", "--version"],
  [0, "--help", "--version"],
  [0, "status"],
  [0, "status", "--root", "../.."],
  [0, "status", "--root=."],
  [0, "status", "--scheme", "semver"],
  [0, "status", "--scheme=calver"],
  [0, "status", "--current-version", "0.0.0"],
  [0, "status", "--current-version=1.2.3"],
  [0, "status", "--changeset-dir", ".changeset"],
  [0, "status", "--changeset-dir", "../../.changeset"],
  [0, "status", "--root", "../..", "--scheme", "semver", "--current-version", "2.0.0"],
  [1, "status", "--scheme", "invalid"],
  [1, "status", "--scheme=invalid"],
  [1, "status", "--scheme"],
  [1, "status", "--root"],
  [1, "status", "--current-version"],
  [1, "status", "--changeset-dir"],
  [1, "status", "--bogus"],
  [1, "status", "--root", "./src"],
];

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd, env, windowsHide: true, timeout: 90_000, maxBuffer: 4 * 1024 * 1024,
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (result.error) throw result.error;
  if (result.signal) throw new Error(command + " terminated by " + result.signal);
  return result;
}

function describe({ status, stdout, stderr }) {
  const preview = bytes => bytes.subarray(0, 300).toString("utf8");
  return { status, stdout: preview(stdout), stderr: preview(stderr) };
}

const selected = values.quick ? cases.slice(0, 6) : cases;
let passed = 0;
for (const [status, ...args] of selected) {
  const label = args.join(" ") || "(no arguments)";
  try {
    const node = run(process.execPath, [...oracle, ...args]);
    if (node.status !== status || (status ? !node.stderr.toString().startsWith("error: ") : !node.stdout.length)) {
      console.error("Invalid Node reference", label, describe(node));
      continue;
    }
    const native = run(binary, args);
    if (native.status !== node.status || !native.stdout.equals(node.stdout) || !native.stderr.equals(node.stderr)) {
      console.error("DIFF", label, { node: describe(node), native: describe(native) });
      continue;
    }
    console.log("MATCH", label, "exit", status);
    passed++;
  } catch (error) {
    console.error("ERROR", label, error.message);
  }
}
console.log(passed + "/" + selected.length + " release CLI cases matched " + process.version);
if (passed !== selected.length) process.exitCode = 1;
