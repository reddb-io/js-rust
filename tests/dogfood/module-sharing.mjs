// Reuse the diagnostic graph. No TypeScript parsing, code generation or Cargo.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export function moduleSharing({ sourceModules }) {
  const modules = new Map(sourceModules.map(item => [item.file, item]));
  if (modules.size !== sourceModules.length) throw new Error("Duplicate source module");
  const roots = new Set();
  const startup = [];
  for (const item of sourceModules) {
    if (!Number.isSafeInteger(item.sourceBytes) || item.sourceBytes < 0) {
      throw new Error("Invalid module size for " + item.file);
    }
    if (item.eager) startup.push(item.file);
    for (const target of item.dynamicDependencies ?? []) roots.add(target);
    for (const target of [...(item.staticDependencies ?? []), ...(item.dynamicDependencies ?? [])]) {
      if (!modules.has(target)) throw new Error("Missing module " + target);
    }
  }
  // Follow static dependencies only. A nested import starts a new root.
  // A visited set also keeps every static cycle together for each root.
  function closure(seeds, exclude) {
    const visited = new Set();
    const stack = [...seeds];
    while (stack.length) {
      const file = stack.pop();
      if (visited.has(file) || exclude?.has(file)) continue;
      visited.add(file);
      for (const next of modules.get(file).staticDependencies ?? []) stack.push(next);
    }
    return visited;
  }
  const eager = closure(startup);
  const owners = new Map();
  for (const root of [...roots].sort()) {
    for (const file of closure([root], eager)) {
      if (!owners.has(file)) owners.set(file, []);
      owners.get(file).push(root);
    }
  }
  const groups = new Map();
  for (const file of [...modules.keys()].sort()) {
    const imports = owners.get(file) ?? [];
    const kind = eager.has(file) ? "startup" : imports.length > 1 ? "shared" : imports.length ? "exclusive" : "unassigned";
    const key = JSON.stringify([kind, imports]);
    if (!groups.has(key)) groups.set(key, { kind, imports, files: [], sourceBytes: 0 });
    const group = groups.get(key);
    group.files.push(file);
    group.sourceBytes += modules.get(file).sourceBytes;
  }
  const ordered = [...groups.values()].sort((a, b) => b.sourceBytes - a.sourceBytes);
  const totals = {};
  for (const { kind, files, sourceBytes } of ordered) {
    totals[kind] ??= { modules: 0, sourceBytes: 0 };
    totals[kind].modules += files.length;
    totals[kind].sourceBytes += sourceBytes;
  }
  return { modules: modules.size, dynamicTargets: roots.size, totals, groups: ordered };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const report = JSON.parse(readFileSync(process.argv[2], "utf8").replace(/^\uFEFF/, ""));
  process.stdout.write(JSON.stringify(moduleSharing(report), null, 2) + "\n");
}
