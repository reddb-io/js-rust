// Compare complete sets of isolated lowering reports, including split runs.
// Counts refer to source ranges, not independent bugs or working executables.
import { readFileSync, realpathSync, statSync } from "node:fs";
import { isAbsolute, relative, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";

function collect(reports) {
  const units = new Set();
  const projects = new Map();
  const sites = new Map();
  for (const report of reports) {
    const { kind, schemaVersion, entry, project, selectedFiles, declarationCatalogSkipped,
      globalInventoriesSkipped, availableUnits, startUnit, analyzedUnits } = report;
    if (kind !== "isolated-lowering-diagnostics" || schemaVersion !== 1 ||
        !entry || !project || !Array.isArray(selectedFiles) ||
        !Number.isInteger(availableUnits) || !Number.isInteger(startUnit) || startUnit < 0 ||
        analyzedUnits !== report.units.length || startUnit + analyzedUnits > availableUnits) {
      throw new Error("Invalid diagnostic report or unit range");
    }
    const config = JSON.stringify([entry, project, selectedFiles, declarationCatalogSkipped,
      globalInventoriesSkipped, availableUnits]);
    if (!projects.has(config)) projects.set(config, new Set());
    const indexes = projects.get(config);
    for (const [offset, unit] of report.units.entries()) {
      const index = startUnit + offset;
      if (indexes.has(index)) throw new Error("Overlapping runs for " + entry);
      indexes.add(index);
      units.add(JSON.stringify([config, index, unit.file, unit.start, unit.end, unit.kind]));
      const messages = unit.diagnostics?.length ? unit.diagnostics : unit.diagnostic ? [unit.diagnostic] : [];
      for (const text of messages) {
        const match = /^JSRN\d+: (.+?):(\d+)\.\.(\d+): (.*)/s.exec(text);
        if (!match) throw new Error("Unrecognized diagnostic " + text);
        const [, file, from, to, reason] = match;
        const start = Number(from), end = Number(to);
        const key = JSON.stringify([file, start, end]);
        if (!sites.has(key)) sites.set(key, { file, start, end, reasons: new Set() });
        sites.get(key).reasons.add(reason.split("\n", 1)[0]);
      }
    }
  }
  for (const [key, indexes] of projects) {
    const config = JSON.parse(key);
    if (indexes.size !== config.at(-1)) throw new Error("Missing units for " + config[0]);
  }
  if (!units.size) throw new Error("Expected at least one diagnostic unit");
  return { units, sites };
}

export function compareDiagnostics(before, after) {
  const left = collect(before);
  const right = collect(after);
  if (left.units.size !== right.units.size || [...left.units].some(key => !right.units.has(key))) {
    throw new Error("Input units or analysis settings differ");
  }
  const list = (sites, include) => [...sites]
    .filter(([key]) => include(key))
    .map(([, site]) => ({ ...site, reasons: [...site.reasons].sort() }))
    .sort((a, b) => a.file.localeCompare(b.file) || a.start - b.start || a.end - b.end);
  const disappeared = list(left.sites, key => !right.sites.has(key));
  const appeared = list(right.sites, key => !left.sites.has(key));
  const remaining = list(right.sites, key => left.sites.has(key));
  return {
    summary: {
      units: right.units.size, before: left.sites.size, after: right.sites.size,
      disappeared: disappeared.length, appeared: appeared.length, remaining: remaining.length,
    },
    appeared, remaining, disappeared,
  };
}

// Only open local sources under the checkout explicitly selected by the caller.
// Offsets refer to UTF-8 bytes. Cache line starts once per file, including CRLF.
function sourceLocations(root) {
  const base = realpathSync(root);
  const sources = new Map();
  const inside = path => {
    const rel = relative(base, path);
    return rel !== ".." && !rel.startsWith(".." + sep) && !isAbsolute(rel);
  };
  return ({ file, start, end }) => {
    if (!sources.has(file)) {
      sources.set(file, null);
      const path = resolve(base, file);
      if (inside(path)) {
        try {
          const real = realpathSync(path);
          if (inside(real) && statSync(real).isFile()) {
            const bytes = readFileSync(real);
            const starts = [0];
            for (let i = 0; i < bytes.length; i++) {
              if (bytes[i] === 10 || (bytes[i] === 13 && bytes[i + 1] !== 10)) starts.push(i + 1);
            }
            sources.set(file, { path: relative(base, path).split(sep).join("/"), starts, bytes });
          }
        } catch (error) {
          if (!["ENOENT", "ENOTDIR", "EACCES", "EPERM"].includes(error.code)) throw error;
        }
      }
    }
    const source = sources.get(file);
    if (!source || end > source.bytes.length || start > end) return file;
    // The compiler may include leading trivia. Link to the first nonblank
    // line while keeping the original byte range for comparisons.
    let offset = start;
    while (offset < end && [9, 10, 11, 12, 13, 32].includes(source.bytes[offset])) offset++;
    if (offset === end) offset = start;
    let lo = 0, hi = source.starts.length;
    while (lo < hi) {
      const mid = Math.floor((lo + hi) / 2);
      if (source.starts[mid] <= offset) lo = mid + 1;
      else hi = mid;
    }
    return source.path + ":" + lo;
  };
}

// Preserve byte offsets even if the original checkout is no longer available.
// Group related failures across files and keep likely cascades at the end.
export function diagnosticChecklist(diff, sourceRoot) {
  const location = sourceRoot ? sourceLocations(sourceRoot) : site => site.file;
  const { units, before, after, disappeared, appeared } = diff.summary;
  const rows = [
    ...diff.appeared.map(site => ({ ...site, state: "New" })),
    ...diff.remaining.map(site => ({ ...site, state: "Existing" })),
  ];
  const category = site => site.reasons[0].split(/[;:\n]/, 1)[0];
  const cascade = site => site.reasons.every(reason => reason.startsWith("unlowered binding"));
  rows.sort((a, b) => Number(cascade(a)) - Number(cascade(b)) ||
    category(a).localeCompare(category(b)) || a.file.localeCompare(b.file) ||
    a.start - b.start || a.end - b.end);
  const cell = text => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;").replaceAll("|", "&#124;").replaceAll("`", "&#96;")
    .replace(/[\r\n]+/g, " ");
  const lines = [
    "# Native diagnostic checklist",
    "",
    `Compared ${units} units. Of ${before} previous locations, ${disappeared} disappeared and ${appeared} new locations appeared. The current run reports ${after} locations.`,
    "",
    `Locations reporting only unlowered bindings (${rows.filter(cascade).length}) appear last. Check failed declarations first. Locations can share one cause.`,
    "",
    "| # | Status | File | Byte range | Diagnostic |",
    "|---:|---|---|---|---|",
  ];
  for (const [index, site] of rows.entries()) {
    const reasons = new Set(site.reasons.map(reason => cell(reason.split("; native subset", 1)[0].slice(0, 180))));
    lines.push(`| ${index + 1} | ${site.state} | ${cell(location(site))} | ${site.start}..${site.end} | ${[...reasons].join("<br>")} |`);
  }
  return lines.join("\n") + "\n";
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2);
  const markdown = args[0] === "--markdown";
  if (markdown) args.shift();
  const sourceRoot = markdown && args[0] === "--source-root" ? args.splice(0, 2)[1] : undefined;
  const split = args.indexOf("--");
  if (split < 1 || split === args.length - 1) {
    throw new Error("Expected baseline.json [more...] -- current.json [more...]");
  }
  const read = path => JSON.parse(readFileSync(path, "utf8").replace(/^\uFEFF/, ""));
  const diff = compareDiagnostics(args.slice(0, split).map(read), args.slice(split + 1).map(read));
  process.stdout.write(markdown ? diagnosticChecklist(diff, sourceRoot) : JSON.stringify(diff, null, 2) + "\n");
}
