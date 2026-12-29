import { execFileSync, spawnSync } from "node:child_process";
import { strict as assert } from "node:assert";
import { fileURLToPath } from "node:url";

// These two tests partition their own fixture lists in tests/native.rs.
const fixtureTests = [
  "ts_and_js_execute_like_node_without_a_javascript_compiler",
  "recent_native_fixtures_match_node_without_engine",
];

export function selectTests(list, shard) {
  assert.match(shard, /^[1-9]\d*\/[1-9]\d*$/);
  const [index, count] = shard.split("/").map(Number);
  const tests = list.split(/\r?\n/)
    .filter(line => line.endsWith(": test"))
    .map(line => line.slice(0, -6));
  const total = list.match(/^(\d+) tests?, \d+ benchmarks?\r?$/m);
  assert.equal(tests.length, Number(total?.[1]), "incomplete native test list");
  assert.equal(new Set(tests).size, tests.length, "duplicate native test");
  for (const name of fixtureTests) assert.ok(tests.includes(name), `missing fixture test: ${name}`);
  const others = tests.filter(name => !fixtureTests.includes(name)).sort();
  assert.ok(index <= count && count <= others.length, `invalid native test shard: ${shard}`);
  return [...others.filter((_, i) => i % count === index - 1), ...fixtureTests];
}

if (import.meta.main) {
  const shard = process.argv[2];
  const cwd = fileURLToPath(new URL("../packages/compiler-rust/", import.meta.url));
  const args = ["test", "--locked", "--test", "native", "--"];
  const list = execFileSync("cargo", [...args, "--list"], {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  const names = selectTests(list, shard);
  console.log(`Running ${names.length} native tests including fixture shard ${shard}`);
  const result = spawnSync("cargo", [...args, "--exact", "--nocapture", "--test-threads=1", ...names], {
    cwd,
    env: { ...process.env, JS_RUST_NATIVE_TEST_SHARD: shard },
    stdio: "inherit",
  });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}
