import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const runner = fileURLToPath(new URL("../../scripts/run-resource-limited.mjs", import.meta.url));
const windows = { skip: process.platform !== "win32" };

function run(memory, script, ...args) {
  const result = spawnSync(process.execPath, [runner, "--", "python", "-I", "-c", script, ...args], {
    env: { ...process.env, JS_RUST_LIMIT_MEMORY: memory },
    encoding: "utf8",
    timeout: 30_000,
    windowsHide: true,
  });
  assert.ifError(result.error);
  return result;
}

test("build job preserves arguments, output and exit code", windows, () => {
  const arg = 'a path with "quotes" and spaces';
  const result = run("128M", "import sys; print(sys.argv[1]); sys.exit(23)", arg);
  assert.equal(result.status, 23, result.stderr);
  assert.equal(result.stdout.trim(), arg);
  assert.match(result.stderr, /Windows job peak .* MiB \/ 128\.0 MiB/);
});

test("invalid memory limits prevent the command from running", windows, () => {
  const result = run("0G", "print('ran')");
  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /JS_RUST_LIMIT_MEMORY/);
});

test("a subprocess cannot allocate beyond the Windows job budget", windows, () => {
  const allocate = [
    "try:",
    "    data = bytearray(192 * 1024 * 1024)",
    "except MemoryError:",
    "    print('denied')",
    "else:",
    "    print('allocated')",
  ].join("\n");
  const result = run("96M", "import subprocess, sys; subprocess.check_call([sys.executable, '-I', '-c', sys.argv[1]])", allocate);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), "denied");
  assert.match(result.stderr, /Windows job peak .* MiB \/ 96\.0 MiB/);
});
