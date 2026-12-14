// node tests/dogfood/protobufjs-native.mjs <compiler> <protobufjs/index.js> <scratch>
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const [driver, library, scratch, loader] = process.argv.slice(2);
assert.ok(driver && library && scratch, "Pass the Rust compiler, protobufjs entry and an isolated scratch directory");
const cwd = resolve(scratch);
mkdirSync(cwd, { recursive: true });
const input = join(cwd, "protobufjs-probe.cjs");
const exe = join(cwd, process.platform === "win32" ? "protobufjs-probe.exe" : "protobufjs-probe");
const entry = JSON.stringify(realpathSync(library).replaceAll("\\", "/"));
writeFileSync(input, `const pb = require(${entry});
console.log(pb.build, typeof pb.parse, typeof pb.Root, typeof pb.Type);
console.log(pb.util.camelCase("red_database"), pb.util.toArray({x: 7, y: 11}).join(","));
if (process.argv[2] === "wire") {
  const writer = pb.Writer.create();
  writer.uint32(8).uint32(150).uint32(16).bool(true);
  const bytes = writer.finish();
  console.log(bytes.length, bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]);
  const reader = pb.Reader.create(bytes);
  console.log(reader.uint32(), reader.uint32(), reader.uint32(), reader.bool());
}
if (process.argv[2] === "schema") {
  const result = pb.parse('syntax = "proto3"; message Item { string title = 1; uint32 total = 2; }');
  const schema = result.root.lookupType("Item");
  console.log(schema.name, schema.fields.title.id, schema.fields.total.type);
}
`);

function run(command, args, env = process.env) {
  const result = spawnSync(command, args, { cwd, env, windowsHide: true });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, result.stderr.toString());
  return result;
}

const built = run(realpathSync(driver), ["build", input, "--crate-bytes", "2300000", "--out", exe]);
const meta = JSON.parse(built.stdout.toString());
assert.equal(meta.project, null);
assert.equal(meta.engine, "none");
assert.equal(meta.externalFfi, false);
assert.equal(meta.semanticDiagnosticsAccepted, false);
for (const name of ["basic", "wire", "schema"]) {
  const expected = run(process.execPath, [input, name]);
  const actual = run(exe, [name], { ...process.env, PATH: "" });
  assert.deepEqual(actual.stdout, expected.stdout, name);
  assert.deepEqual(actual.stderr, expected.stderr, name);
  console.log("MATCH", name, "exit", actual.status, "stdout bytes", actual.stdout.length);
}

// A separate consumer forces initialization of the descriptor graph and
// construction of the message types before any API is invoked.
if (loader) {
  const file = join(cwd, "proto-loader.cjs");
  const target = join(cwd, process.platform === "win32" ? "proto-loader.exe" : "proto-loader");
  const entry = JSON.stringify(realpathSync(loader).replaceAll("\\", "/"));
  writeFileSync(file, `const loader = require(${entry});
console.log(Object.keys(loader).sort().join(","));
console.log(typeof loader.loadSync, typeof loader.fromJSON);
`);
  const build = run(realpathSync(driver), ["build", file, "--no-engine", "--crate-bytes", "2300000", "--out", target]);
  const metadata = JSON.parse(build.stdout.toString());
  assert.equal(metadata.project, null);
  assert.equal(metadata.engine, "none");
  assert.equal(metadata.externalFfi, false);
  assert.equal(metadata.semanticDiagnosticsAccepted, false);
  const reference = run(process.execPath, [file]);
  assert.ok(reference.stdout.includes("function function"));
  const actual = run(target, [], { ...process.env, PATH: "" });
  assert.deepEqual(actual.stdout, reference.stdout);
  assert.deepEqual(actual.stderr, reference.stderr);
  console.log("MATCH proto-loader exit", actual.status, "stdout bytes", actual.stdout.length);
}
