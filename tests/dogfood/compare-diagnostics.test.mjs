import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { compareDiagnostics, diagnosticChecklist } from "./compare-diagnostics.mjs";

function shard(index, diagnostics = []) {
  return {
    kind: "isolated-lowering-diagnostics", schemaVersion: 1,
    entry: "C:/app/main.ts", project: "C:/app/tsconfig.json", selectedFiles: ["C:/app/main.ts"],
    availableUnits: 2, startUnit: index, analyzedUnits: 1,
    declarationCatalogSkipped: false, globalInventoriesSkipped: false,
    units: [{ file: "C:/app/main.ts", start: index * 10, end: index * 10 + 9,
      kind: "ExpressionStatement", diagnostics }],
  };
}

test("compares split runs by location and keeps all reasons for a repeated location", () => {
  const same = "JSRN1001: C:/lib/state.ts:19..20: call";
  const old = "JSRN1001: C:/lib/state.ts:12..15: argument";
  const added = "JSRN1001: C:/lib/state.ts:12..16: argument";
  const left = [shard(0, [same, old]), shard(1, [same])];
  const right = [shard(1, [added, same]), shard(0, [same + " failed", same])];
  const diff = compareDiagnostics(left, right);
  assert.deepEqual(diff.summary, {
    units: 2, before: 2, after: 2, disappeared: 1, appeared: 1, remaining: 1,
  });
  assert.deepEqual(diff.remaining[0], {
    file: "C:/lib/state.ts", start: 19, end: 20, reasons: ["call", "call failed"],
  });
  assert.equal(diff.appeared[0].end, 16);
  assert.equal(diff.disappeared[0].end, 15);
});

test("checklist groups repeated locations, escapes table cells and puts missing bindings last", () => {
  const old = "JSRN1001: C:/lib/state.ts:0..1: unlowered binding; native subset only, no fallback";
  const added = "JSRN1001: C:/lib/a.ts:2..7: type A | B<T>";
  const diff = compareDiagnostics([shard(0, [old]), shard(1)], [
    shard(0, [old, added]), shard(1, [added, added + ' failed']),
  ]);
  const list = diagnosticChecklist(diff);
  assert.match(list, /current run reports 2 locations/);
  assert.match(list, /only unlowered bindings \(1\) appear last/);
  assert.match(list, /1 \| New .*2\.\.7 \| type A &#124; B&lt;T&gt;<br>type A &#124; B&lt;T&gt; failed/);
  assert.match(list, /2 \| Existing .*0\.\.1 \| unlowered binding \|/);
  assert.equal(list.match(/^\| \d+/gm).length, 2);
});

test("optional local lines use UTF-8 byte offsets and preserve missing and external references", t => {
  const root = mkdtempSync(join(tmpdir(), "diagnostics-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  writeFileSync(join(root, "one.ts"), "ação\r\na\nb\rfinal");
  const diagnostics = [
    "JSRN1001: one.ts:6..9: leading newline",
    "JSRN1001: one.ts:8..9: first",
    "JSRN1001: one.ts:10..11: second",
    "JSRN1001: one.ts:12..13: third",
    "JSRN1001: one.ts:89..90: beyond",
    "JSRN1001: absent.ts:0..1: missing",
    "JSRN1001: ../outside.ts:0..1: external",
  ];
  const diff = compareDiagnostics([shard(0), shard(1)], [shard(0, diagnostics), shard(1)]);
  const list = diagnosticChecklist(diff, root);
  assert.match(list, /one\.ts:2 \| 6\.\.9/);
  assert.match(list, /one\.ts:2 \| 8\.\.9/);
  assert.match(list, /one\.ts:3 \| 10\.\.11/);
  assert.match(list, /one\.ts:4 \| 12\.\.13/);
  assert.match(list, /one\.ts \| 89\.\.90/);
  assert.match(list, /absent\.ts \| 0\.\.1/);
  assert.match(list, /\.\.\/outside\.ts \| 0\.\.1/);
  assert.doesNotMatch(diagnosticChecklist(diff), /one\.ts:2/);
});

test("refuses missing or overlapping shards, different inputs and unrecognized diagnostics", () => {
  const all = [shard(0), shard(1)];
  assert.throws(() => compareDiagnostics(all, [shard(1)]), /Missing units/);
  assert.throws(() => compareDiagnostics(all, [...all, shard(1)]), /Overlapping/);
  const quick = all.map(report => ({ ...report, declarationCatalogSkipped: true }));
  assert.throws(() => compareDiagnostics(all, quick), /settings differ/);
  const changed = [shard(0), shard(1)];
  changed[0].units[0].end++;
  assert.throws(() => compareDiagnostics(all, changed), /settings differ/);
  assert.throws(() => compareDiagnostics(all, [shard(0, ["panic"]), shard(1)]), /Unrecognized/);
});
