import { expect, test } from "vitest";
import { VOID, type IrLibFn, type IrModule } from "../ir/ir.js";
import { LIB_FN_SIGS } from "../ir/validate.js";
import { evaluateLibraryFences, resolveLibraryFences } from "./fence-eval.js";

const fsSpellings: [string, IrLibFn][] = [
  ["node-builtin.fs.openSync", "fs.openModeSync"],
  ["node-builtin.fs.constants.openFlags", "fs.openFlagConstant"],
  ["node-builtin.fs.closeSync", "fs.closeNullish"],
  ["node-builtin.fs.appendFileSync", "fs.appendFileFdSync"],
  ["node-builtin.fs.writeFileSync", "fs.writeFileFdSync"],
  ["node-builtin.fs.ftruncateSync", "fs.ftruncateSync"],
];

const loc = { file: "entry.ts", start: 21, end: 42 };

// The fence walk consumes reached IR facts, independently of which backend
// implements this overload. It must also work for imported/rebased bodies.
function moduleCalling(fn: IrLibFn): IrModule {
  const signature = LIB_FN_SIGS[fn];
  return { irVersion: 13, sourceFile: "entry.ts", entry: "main", functions: [{
    name: "main", params: [], locals: [], returnType: VOID, loc,
    body: [{ kind: "exprStmt", loc, expr: { kind: "libCall", fn, args: [], type: signature.result, loc } }],
  }] };
}

test.each<[string, IrLibFn]>([
  ...fsSpellings,
  ["node-builtin.fs.openSync", "fs.openNumericSync"],
  ["node-builtin.crypto.randomFillSync", "crypto.randomFillRest"],
  ["node-builtin.crypto.randomBytes", "crypto.randomBytesCb"],
  ["node-builtin.process.exitCode", "process.setExitCode"],
  ["stdlib.date.parse", "date.parse"],
])("%s denies alternate IR spelling %s at its source location", (id, fn) => {
  const resolved = resolveLibraryFences([{ path: "fence", id, teaching: "use an explicit input" }]);
  expect(resolved.ok).toBe(true);
  if (!resolved.ok) throw new Error(resolved.detail);
  const mod = moduleCalling(fn);
  const profile = { name: "deterministic", teachings: {}, fences: resolved.fences };
  const diagnostics = evaluateLibraryFences(mod, profile);
  expect(diagnostics).toHaveLength(1);
  expect(diagnostics[0]).toMatchObject({ code: "JSR4008", loc, note: "from the 'deterministic' profile: use an explicit input" });
  expect(diagnostics[0]!.message).toContain(id);
  mod.functions[0]!.body = [];
  expect(evaluateLibraryFences(mod, profile)).toEqual([]);
});

test.each(fsSpellings)("filesystem root and prefix cover %s via %s", (id, fn) => {
  const mod = moduleCalling(fn);
  for (const declaration of [{ id: "node-builtin.fs" }, { prefix: "node-builtin.fs." }]) {
    const resolved = resolveLibraryFences([{ path: "fence", ...declaration }]);
    if (!resolved.ok) throw new Error(resolved.detail);
    const diagnostics = evaluateLibraryFences(mod, { name: "deterministic", teachings: {}, fences: resolved.fences });
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]).toMatchObject({ code: "JSR4008", loc });
    expect(diagnostics[0]!.message).toContain(declaration.id ?? id);
  }
});

test("reading file flags and opening a file are independently fenceable", () => {
  for (const [id, fn] of [
    ["node-builtin.fs.openSync", "fs.openFlagConstant"],
    ["node-builtin.fs.constants.openFlags", "fs.openModeSync"],
  ] as const) {
    const resolved = resolveLibraryFences([{ path: "fence", id }]);
    if (!resolved.ok) throw new Error(resolved.detail);
    expect(evaluateLibraryFences(moduleCalling(fn), {
      name: "deterministic", teachings: {}, fences: resolved.fences,
    })).toEqual([]);
  }
});
