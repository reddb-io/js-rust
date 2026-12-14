// node tests/dogfood/red-dev-native.mjs <red-dev-checkout> <native-executable> <bun-executable>
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const args = process.argv.slice(2);
assert.equal(args.length, 3, "Expected checkout, native executable and Bun executable");
const [root, native, bun] = args.map(path => realpathSync(path));
const entry = join(root, "src/main.ts");
assert.equal(process.versions.node.split(".")[0], "24", "Use Node 24 for the startup guard");

function run(executable, argv) {
  const cwd = mkdtempSync(join(tmpdir(), "red-dev-check-"));
  try {
    // Keep Bun's transpilation cache and the native binary's bundled files
    // inside this invocation. These flags return before any provider runs.
    const env = { CI: "1", NO_COLOR: "1", PATH: "", BUN_INSTALL_AUTO: "disable", DO_NOT_TRACK: "1" };
    for (const key of ["SystemRoot", "WINDIR", "SYSTEMDRIVE", "PROCESSOR_ARCHITECTURE", "COMSPEC"]) {
      if (process.env[key]) env[key] = process.env[key];
    }
    for (const key of ["HOME", "USERPROFILE", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA",
      "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"]) {
      env[key] = cwd;
    }
    const result = spawnSync(executable, argv, {
      cwd, env, timeout: 75_000, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
    });
    if (result.error) throw result.error;
    assert.equal(result.signal, null);
    return { status: result.status, stdout: result.stdout, stderr: result.stderr };
  } finally {
    rmSync(cwd, { recursive: true, force: true, maxRetries: 3 });
  }
}

for (const flag of ["--help", "--version", "-h", "-V"]) {
  const node = run(process.execPath, [entry, flag]);
  assert.equal(node.status, 1);
  assert.equal(node.stdout.length, 0);
  assert.match(node.stderr.toString(), /^fail red-dev runs on bun/);
  const reference = run(bun, [entry, flag]);
  assert.equal(reference.status, 0);
  assert.ok(reference.stdout.length);
  assert.equal(reference.stderr.length, 0);
  const actual = run(native, [flag]);
  assert.deepEqual(actual, reference);
  console.log("MATCH red-dev", flag, "Bun reference, stdout bytes", reference.stdout.length);
}
