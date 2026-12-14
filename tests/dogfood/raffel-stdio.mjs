// Exercise Raffel's actual stdio transport. Close stdin only after the last
// reply because the application exits immediately on EOF.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const [cwd, exe] = process.argv.slice(2, 4).map(path => realpathSync(path));
assert.ok(cwd && exe, "Pass the installed Raffel checkout and the compiled CLI");
const methods = [
  ["initialize", { protocolVersion: "2025-03-26", capabilities: {}, clientInfo: { name: "local", version: "1" } }],
  ["notifications/initialized"], ["ping"], ["tools/list"], ["prompts/list"],
  ["resources/list"], ["resources/templates/list"],
];
if (process.argv.includes("--call")) {
  methods.push(["tools/call", { name: "raffel_getting_started", arguments: {} }]);
}

async function run(command, args) {
  const home = mkdtempSync(join(tmpdir(), "raffel-mcp-"));
  // Use Raffel's JSON logger on both sides. Its development formatter
  // otherwise starts a JS worker before the stdio transport can open.
  const env = { CI: "1", NO_COLOR: "1", LOG_FORMAT: "json", PATH: command === exe ? "" : process.env.PATH };
  for (const key of ["SystemRoot", "WINDIR", "SYSTEMDRIVE", "PROCESSOR_ARCHITECTURE", "COMSPEC", "PATHEXT"]) {
    if (process.env[key]) env[key] = process.env[key];
  }
  for (const key of ["HOME", "USERPROFILE", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA",
    "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"]) {
    env[key] = home;
  }
  const child = spawn(command, [...args, "mcp"], { cwd, env, windowsHide: true, timeout: 60_000 });
  const closed = once(child, "close");
  const rl = createInterface({ input: child.stdout });
  const lines = rl[Symbol.asyncIterator]();
  let stderr = "";
  child.stderr.setEncoding("utf8").on("data", chunk => { stderr += chunk; });
  const replies = {};
  try {
    for (const [index, [method, params = {}]] of methods.entries()) {
      const notification = method.startsWith("notifications/");
      const id = notification ? undefined : index + 1;
      child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
      if (notification) continue;
      const { value, done } = await lines.next();
      assert.equal(done, false, method + " closed unexpectedly " + stderr.slice(0, 500));
      const reply = JSON.parse(value);
      assert.equal(reply.jsonrpc, "2.0");
      assert.equal(reply.id, id, method);
      assert.ok(reply.result && !reply.error, value.slice(0, 200));
      replies[method] = reply.result;
    }
    child.stdin.end();
    assert.equal((await lines.next()).done, true, "Unexpected extra reply");
    assert.deepEqual(await closed, [0, null], stderr.slice(0, 500));
    assert.equal(stderr, "");
    return replies;
  } finally {
    rl.close();
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await closed.finally(() => rmSync(home, { recursive: true, force: true, maxRetries: 3 }));
  }
}

const expected = await run(process.execPath, ["--import", "tsx", join(cwd, "src/mcp/cli.ts")]);
assert.ok(expected["tools/list"].tools.length > 0);
if (expected["tools/call"]) {
  assert.ok(expected["tools/call"].content.length > 0 && !expected["tools/call"].isError);
}
const actual = await run(exe, []);
for (const method of Object.keys(expected)) {
  assert.deepEqual(actual[method], expected[method], method);
  console.log("MATCH", method);
}
