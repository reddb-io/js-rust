// Run with Node 24 and the original checkout's installed tsx.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const args = process.argv.slice(2);
const raffel = args[2] === "--raffel";
const jsonLog = raffel && args[3] === "--json-log";
assert.equal(args.length, jsonLog ? 4 : raffel ? 3 : 2, "Pass the checkout, native executable and optionally --raffel [--json-log]");
assert.equal(process.versions.node.split(".")[0], "24", "Use Node 24 to run the original CLI");
const [cwd, binary] = args.slice(0, 2).map(path => realpathSync(path));
const entry = join(cwd, raffel ? "src/mcp/cli.ts" : "src/cli/bootstrap.ts");
const { version } = JSON.parse(readFileSync(join(cwd, "package.json"), "utf8"));

function run(command, argv) {
  const home = mkdtempSync(join(tmpdir(), raffel ? "raffel-cli-" : "recker-cli-"));
  try {
    const env = { CI: "1", NO_COLOR: "1", TSX_DISABLE_CACHE: "1" };
    if (jsonLog) env.LOG_FORMAT = "json";
    for (const key of ["PATH", "SystemRoot", "WINDIR", "SYSTEMDRIVE", "PROCESSOR_ARCHITECTURE", "COMSPEC", "PATHEXT"]) {
      if (process.env[key]) env[key] = process.env[key];
    }
    for (const key of ["HOME", "USERPROFILE", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA",
      "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"]) {
      env[key] = home;
    }
    if (raffel && command === binary) env.PATH = "";
    const result = spawnSync(command, argv, {
      cwd, env, windowsHide: true, timeout: 120_000, stdio: ["ignore", "pipe", "pipe"],
    });
    if (result.error) throw result.error;
    assert.equal(result.signal, null);
    return result;
  } finally {
    rmSync(home, { recursive: true, force: true, maxRetries: 3 });
  }
}

// At 8501b56, Recker treats --version as a host and attempts a GET.
for (const argv of [["--help"], raffel ? ["--version"] : ["version", "short"]]) {
  try {
    const reference = run(process.execPath, ["--import", "tsx", entry, ...argv]);
    assert.equal(reference.status, 0, reference.stderr.toString("utf8", 0, 300));
    assert.equal(reference.stderr.length, 0, "Unexpected stderr from Node");
    if (argv[0] === "--help") assert.ok(reference.stdout.includes(raffel ? "raffel" : "rek"), "Missing help text");
    else if (raffel) assert.match(reference.stdout.toString().trim(), /^raffel-mcp version .+/);
    else assert.equal(reference.stdout.toString().trim(), version);
    const native = run(binary, argv);
    assert.equal(native.status, reference.status, native.stderr.toString("utf8", 0, 300));
    for (const stream of ["stdout", "stderr"]) {
      if (!native[stream].equals(reference[stream])) {
        console.error(stream, { node: reference[stream].toString("utf8", 0, 300), native: native[stream].toString("utf8", 0, 300) });
        throw new Error("Different " + stream);
      }
    }
    console.log("MATCH", ...argv, "exit", native.status, "stdout bytes", native.stdout.length);
  } catch (error) {
    console.error("ERROR", ...argv, error.message);
    process.exitCode = 1;
  }
}
