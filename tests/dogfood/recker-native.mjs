// Run with Node 24 and the original checkout's installed tsx.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const args = process.argv.slice(2);
const raffel = args[2] === "--raffel";
const jsonLog = raffel && args.includes("--json-log");
const sweep = raffel && args.includes("--sweep");
assert.equal(args.length, 2 + Number(raffel) + Number(jsonLog) + Number(sweep),
  "Pass the checkout, native executable and optionally --raffel [--json-log] [--sweep]");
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
const cases = [["--help"], raffel ? ["--version"] : ["version", "short"]];
if (sweep) {
  cases.push(["--list-categories"], ["new"], ["explain"], ["-h"], ["-v"], ["help"], ["mcp", "--list-categories"]);
  for (const name of ["mcp", "new", "mock", "inspect", "doctor", "explain", "playground", "contract-tests"]) {
    for (const option of ["--help", "-v", "--version"]) cases.push([name, option]);
  }
}
let matched = 0;
for (const argv of cases) {
  try {
    const reference = run(process.execPath, ["--import", "tsx", entry, ...argv]);
    const missingArgument = argv.length === 1 && ["new", "explain"].includes(argv[0]);
    assert.equal(reference.status, missingArgument ? 1 : 0, reference.stderr.toString("utf8", 0, 300));
    if (missingArgument && argv[0] === "explain") assert.match(reference.stderr.toString(), /requires a subject/);
    else assert.equal(reference.stderr.length, 0, "Unexpected stderr from Node");
    if (argv[0] === "--help") assert.ok(reference.stdout.includes(raffel ? "raffel" : "rek"), "Missing help text");
    else if (!raffel) assert.equal(reference.stdout.toString().trim(), version);
    else if (argv[0] === "--version") assert.match(reference.stdout.toString().trim(), /^raffel-mcp version .+/);
    const native = run(binary, argv);
    assert.equal(native.status, reference.status, native.stderr.toString("utf8", 0, 300));
    for (const stream of ["stdout", "stderr"]) {
      if (!native[stream].equals(reference[stream])) {
        console.error(stream, { node: reference[stream].toString("utf8", 0, 300), native: native[stream].toString("utf8", 0, 300) });
        throw new Error("Different " + stream);
      }
    }
    console.log("MATCH", ...argv, "exit", native.status, "stdout bytes", native.stdout.length);
    matched++;
  } catch (error) {
    console.error("ERROR", ...argv, error.message);
    process.exitCode = 1;
  }
}
if (sweep) console.log("Matched", matched, "of", cases.length, "commands");
