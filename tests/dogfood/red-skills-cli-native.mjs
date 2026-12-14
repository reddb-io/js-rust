// Run with Node 24 and the consumer's installed tsx after building apps/<app>/src/cli.ts.
// node tests/dogfood/red-skills-cli-native.mjs <red-skills-checkout> <brain|rsp|redskilled> <native-executable>
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { realpathSync } from "node:fs";
import { join } from "node:path";

const args = process.argv.slice(2);
assert.equal(args.length, 3, "Pass the red-skills checkout, app name and native executable");
const [root, app, executable] = args;
assert.ok(["brain", "rsp", "redskilled"].includes(app), "Choose brain, rsp or redskilled");
assert.equal(process.versions.node.split(".")[0], "24", "Use Node 24 as the reference runtime");
const cwd = realpathSync(join(root, "apps", app));
const binary = realpathSync(executable);
const env = { ...process.env, TSX_DISABLE_CACHE: "1" };
for (const key of Object.keys(env)) {
  if (/^(GITHUB_|GH_|RED_BUILD_|BRAIN_|RSP_|REDSKILLED_|NODE_OPTIONS$|JS_RUST_TRACE_)/i.test(key)) delete env[key];
}

// The RSP and redskilled guards compare import.meta.url to a file URL built from argv[1].
// Use the URL spelling for Windows drive paths and escaped characters. Leave
// the actual CLI arguments intact and resolve tsx from the selected app.
const launcher = `
  import { pathToFileURL } from "node:url";
  const entry = pathToFileURL("./src/cli.ts");
  process.argv[1] = entry.href.slice("file://".length);
  await import(entry.href);
`;
const oracle = app === "brain"
  ? ["--import", "tsx", "./src/cli.ts"]
  : ["--import", "tsx", "--input-type=module", "-e", launcher, "--", "cli"];

function run(command, argv) {
  const result = spawnSync(command, argv, {
    cwd, env, windowsHide: true, timeout: 90_000, stdio: ["ignore", "pipe", "pipe"],
  });
  if (result.error) throw result.error;
  if (result.signal) throw new Error(command + " terminated by " + result.signal);
  return result;
}

function describe({ status, stdout, stderr }) {
  return { status, stdout: stdout.toString("utf8", 0, 300), stderr: stderr.toString("utf8", 0, 300) };
}

// These flags return before either CLI opens a store or contacts the daemon.
for (const flag of ["--help", "--version"]) {
  try {
    const node = run(process.execPath, [...oracle, flag]);
    if (node.status !== 0 || node.stderr.length || !node.stdout.includes(app)) {
      console.error("Invalid Node reference", app, flag, describe(node));
      process.exitCode = 1;
      continue;
    }
    const native = run(binary, [flag]);
    if (native.status !== node.status || !native.stdout.equals(node.stdout) || !native.stderr.equals(node.stderr)) {
      console.error("DIFF", app, flag, { node: describe(node), native: describe(native) });
      process.exitCode = 1;
      continue;
    }
    console.log("MATCH", app, flag, "exit", native.status, "stdout bytes", native.stdout.length);
  } catch (error) {
    console.error("ERROR", app, flag, error.message);
    process.exitCode = 1;
  }
}
