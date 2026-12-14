import assert from "node:assert/strict";
import { test } from "node:test";
import { moduleSharing } from "./module-sharing.mjs";

function item(file, staticDependencies = [], dynamicDependencies = []) {
  return { file, sourceBytes: 10, eager: file === "main", staticDependencies, dynamicDependencies };
}

test("nested dynamic imports stay lazy and shared cycles are counted once", () => {
  const sourceModules = [
    item("main", ["start"], ["a", "b", "a", "start"]),
    item("start"),
    item("a", ["cycle1", "start"], ["nested"]),
    item("b", ["cycle2"]),
    item("cycle1", ["cycle2"]),
    item("cycle2", ["cycle1"]),
    item("nested"),
    item("orphan"),
  ];
  const result = moduleSharing({ sourceModules });
  assert.deepEqual(result, moduleSharing({ sourceModules: [...sourceModules].reverse() }));
  assert.equal(result.dynamicTargets, 4);
  assert.deepEqual(result.totals, {
    startup: { modules: 2, sourceBytes: 20 },
    shared: { modules: 2, sourceBytes: 20 },
    exclusive: { modules: 3, sourceBytes: 30 },
    unassigned: { modules: 1, sourceBytes: 10 },
  });
  assert.deepEqual(result.groups.find(group => group.kind === "shared").imports, ["a", "b"]);
  assert.deepEqual(result.groups.find(group => group.files.includes("nested")).imports, ["nested"]);
});

test("report rejects incomplete graphs", () => {
  assert.throws(() => moduleSharing({ sourceModules: [item("main", ["missing"])] }), /Missing/);
  assert.throws(() => moduleSharing({ sourceModules: [item("main", [], ["missing"])] }), /Missing/);
  assert.throws(() => moduleSharing({ sourceModules: [item("a"), item("a")] }), /Duplicate/);
});
