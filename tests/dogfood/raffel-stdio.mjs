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
const sweep = process.argv.includes("--sweep");
const embedded = process.argv.includes("--embedded-json");
if (process.argv.includes("--call") || sweep) {
  methods.push(["tools/call", { name: "raffel_getting_started", arguments: {} }]);
}
if (sweep) {
  const tool = (name, args = {}, error) =>
    methods.push(["tools/call", { name: "raffel_" + name, arguments: args }, error]);
  for (const name of ["version", "list_guides", "list_interceptors", "list_adapters",
    "api_patterns", "feature_catalog", "proxy_capabilities"]) tool(name);
  tool("search", { query: "routing" });
  for (const topic of ["quickstart", "auth", "sessions", "providers"]) tool("get_guide", { topic });
  tool("create_server", { name: "fixture" });
  tool("get_adapter", { name: "http" });
  tool("get_interceptor", { name: "cache" });
  tool("explain_error", { code: "NOT_FOUND" });
  tool("nonexistent", {}, -32602);
  tool("search");
  for (const topic of ["quickstart", "auth", "sessions", "providers", "rest-api", "migration", "not-a-guide"]) {
    methods.push(["resources/read", { uri: "raffel://guide/" + topic }]);
  }
  for (const name of ["create_rest_api", "add_caching", "add_rate_limiting", "missing"]) {
    methods.push(["prompts/get", { name, arguments: {} }, name === "missing" ? -32602 : undefined]);
  }
  methods.push(["nosuchmethod", {}, -32601]);
}

async function run(command, args) {
  const home = mkdtempSync(join(tmpdir(), "raffel-mcp-"));
  // Use Raffel's JSON logger on both sides. Its development formatter
  // otherwise starts a JS worker before the stdio transport can open.
  const env = { CI: "1", NO_COLOR: "1", PATH: command === exe ? "" : process.env.PATH };
  if (!embedded || command !== exe) env.LOG_FORMAT = "json";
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
  const replies = [];
  try {
    for (const [index, [method, params = {}, expectedError]] of methods.entries()) {
      const notification = method.startsWith("notifications/");
      const id = notification ? undefined : index + 1;
      child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
      if (notification) continue;
      const { value, done } = await lines.next();
      assert.equal(done, false, method + " closed unexpectedly " + stderr.slice(0, 500));
      const reply = JSON.parse(value);
      assert.equal(reply.jsonrpc, "2.0");
      const label = [id, method, params.name || params.uri].filter(Boolean).join(" ");
      assert.equal(reply.id, id, label + " " + value.slice(0, 180));
      if (expectedError !== undefined) assert.equal(reply.error?.code, expectedError, label);
      else assert.ok(reply.result && !reply.error, value.slice(0, 200));
      replies.push({ label, method, reply });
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
assert.ok(expected.find(item => item.method === "tools/list").reply.result.tools.length > 0);
const firstCall = expected.find(item => item.method === "tools/call");
if (firstCall) assert.ok(firstCall.reply.result.content.length > 0 && !firstCall.reply.result.isError);
const actual = await run(exe, []);
assert.equal(actual.length, expected.length);
for (const [index, { label, reply }] of expected.entries()) {
  assert.deepEqual(actual[index].reply, reply, label);
  console.log("MATCH", label);
}
console.log("Matched", actual.length, "responses");
