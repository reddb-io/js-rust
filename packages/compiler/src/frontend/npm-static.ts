/* The --npm-static opt-in: compile a named npm package's runtime source
 * STATICALLY, as ordinary program modules, instead of island-running it
 * under --dynamic.
 *
 * The doctrine (slice 2 of the npm story): a package that ships readable,
 * unminified JS alongside its .d.ts, or executable TypeScript as both its
 * runtime and type surface, can compile through the same frontend the
 * program's own sources use. Inference types the bodies, and every
 * statement the lowering cannot honor becomes the standard runtime fence
 * (the trap throws AT the statement if the program ever drives it — never
 * silent trust). The .d.ts is deliberately DROPPED from the opted-in
 * package's resolution: a declaration is a CLAIM about the body, and the
 * compiled artifact must be built from what the body provably is, not
 * from what the declaration says it should be. Self-contained type-only
 * exports can return through npm-static-types.ts's JSDoc bridge, without
 * replacing executable signatures. Program-side use sites
 * therefore typecheck against the INFERRED export surface. If the only
 * consumer errors are lost callback-parameter contexts, npm-static-context
 * additionally requires the original declaration-based authoring check to
 * pass before those callbacks enter checked dynamic lowering. Declaration
 * value signatures are never copied into the native program. Where the
 * package's own JSDoc (usually written against that same .d.ts) types a
 * boundary, the declared types flow in through inference and the runtime
 * fences guard the sites the checker could not prove.
 *
 * MECHANISM. Resolution is the single lever:
 *   - tsgo's server-side resolution reads package.json and probes sibling
 *     .d.ts files through the host's virtual-FS hooks, so an opted-in
 *     package's package.json is SHADOWED (its "types"/"typings" fields and
 *     every "types" condition inside "exports" removed), its shipped
 *     declaration files are HIDDEN (fileExists answers false), and its
 *     @types twin is hidden whole — the bundler resolution then lands on
 *     the shipped JS, which allowJs + maxNodeModuleJsDepth admit into the
 *     program as checkable source.
 *   - js-rust's own resolver (resolve.ts) mirrors the same answer: for an
 *     opted-in package the types pass is skipped, the "types" export
 *     condition is dropped, and the @types mangling never runs.
 * Both worlds agreeing, the package's entry (and its internal relative
 * graph) joins userFiles/moduleOrder exactly like program JS, and the
 * whole existing CJS/ESM module machinery — require discipline, the CJS
 * lexer link check, export-identity analysis, %init ordering — applies
 * unchanged.
 *
 * FAILURE MODE: all-or-nothing per package, island fallback. A preflight
 * diagnostic anchored in an opted-in package's files (an unsupported
 * require form, an unshimmed builtin, a resolution miss) marks the
 * package as an OFFENDER; the frontend rebuilds without it and the
 * import takes today's island path (--dynamic) or the requires-dynamic
 * diagnostic (static builds). The fallback is reported in the coverage
 * report, never as a build failure. Checker errors inside opted-in
 * package files do NOT fail preflight and do NOT trigger fallback: the
 * package's author checked it under a different tsconfig, the program's
 * author cannot fix it, and the JS design already says where inference
 * gaps land — the per-statement runtime fences.
 *
 * STATE. One compile at a time: the active set is module state, written
 * by loadProgram (empty when the flag is off) and read by resolve.ts,
 * program.ts, and the lowering. The CLI and the test harness both drive
 * whole compiles sequentially per process, and every loadProgram resets
 * the state, so a flagless compile after a flagged one sees a clean
 * slate. */

import {
  applyNpmStaticDeclarationOverloads,
  applyNpmStaticDeclarationProperties,
  thirdPartyDeclarationReason,
} from "./npm-static-declarations.js";
import type { NpmStaticDeclarationOverloads, NpmStaticDeclarationProperties } from "./npm-static-declarations.js";
import { rewriteBundlerCjsExports } from "./npm-static-rewrite.js";
import { RuntimeTypeBridge, resetRuntimeTypeBridgeFiles } from "./npm-static-types.js";
import { isJsSourceFileName, isTsSourceFileName } from "./tsc-codes.js";
import { npmPackageNameOf, registerWorkspacePackage, workspacePackageOfPath } from "./workspace-registry.js";
import { trackedReadFile, trackedRealpath } from "./input-tracker.js";
import { looksUnminified } from "./npm-static-readability.js";

let activePackages: ReadonlySet<string> = new Set();
let declarationOverloads: ReadonlyMap<string, NpmStaticDeclarationOverloads> = new Map();
let declarationProperties: ReadonlyMap<string, NpmStaticDeclarationProperties> = new Map();

/** Offender records of the CURRENT load attempt: packages whose static
 * compilation the preflight had to refuse, with the first reason. The
 * frontend's fallback loop consumes these and rebuilds without them. */
const offenders = new Map<string, string>();

/** Per-load cache of the bundler-CJS export rewrite (npm-static-rewrite.ts):
 * the host probes the same file many times, and the rewrite parses. */
const rewriteCache = new Map<string, string | null>();

export function setNpmStaticPackages(packages: Iterable<string>): void {
  activePackages = new Set(packages);
  declarationOverloads = new Map();
  declarationProperties = new Map();
  offenders.clear();
  rewriteCache.clear();
  resetRuntimeTypeBridgeFiles();
  realpathProbed.clear();
}

export function setNpmStaticDeclarationOverloads(
  overloads: ReadonlyMap<string, NpmStaticDeclarationOverloads>,
  properties: ReadonlyMap<string, NpmStaticDeclarationProperties> = new Map(),
): void {
  declarationOverloads = overloads;
  declarationProperties = properties;
  rewriteCache.clear();
}

export function npmStaticActive(): boolean {
  return activePackages.size > 0;
}

export function isNpmStaticPackage(name: string | null): boolean {
  return name !== null && activePackages.has(name);
}

/** The opted-in package a path belongs to, or null. Attribution uses the
 * INNERMOST node_modules segment (a nested install is its own package);
 * paths with NO node_modules segment consult the workspace registry — an
 * opted-in WORKSPACE package's files live at realpaths outside every
 * node_modules (the symlinked-install shape), and they are that package's
 * files for every consumer of this answer: the fallback loop's offender
 * attribution, the checker-error suppression, and the program-source
 * classification (islandJsFile/userFiles) all agree the opt-in claims
 * them. */
export function npmStaticPackageOfPath(path: string): string | null {
  const pkg = npmPackageNameOf(path);
  if (pkg !== null) return activePackages.has(pkg) ? pkg : null;
  const ws = workspacePackageOfPath(path.split("\\").join("/"));
  return ws !== null && activePackages.has(ws) ? ws : null;
}

/** Records why a package cannot compile statically this attempt (first
 * reason wins — one line per package in the coverage note). */
export function reportNpmStaticOffender(pkg: string, reason: string): void {
  if (activePackages.has(pkg) && !offenders.has(pkg)) offenders.set(pkg, reason);
}

export function npmStaticOffenders(): ReadonlyMap<string, string> {
  return offenders;
}

/** The DefinitelyTyped name mangling ("@scope/pkg" → "scope__pkg") — the
 * @types twin that must hide alongside the package's own declarations. */
function mangledTypesName(name: string): string {
  return name.startsWith("@") ? name.slice(1).replace("/", "__") : name;
}

/** See shadowTargetOf: realpaths an opted-in package's node_modules dir
 * once per load and registers workspace-symlinked installs. */
const realpathProbed = new Set<string>();

function registerWorkspaceRealpath(pkg: string, nmDir: string): void {
  if (realpathProbed.has(nmDir)) return;
  realpathProbed.add(nmDir);
  const real = trackedRealpath(nmDir)?.split("\\").join("/");
  if (real !== undefined && real !== nmDir && !real.includes("/node_modules/")) {
    registerWorkspacePackage(pkg, real);
  }
}

/** node_modules path classification for the fs shadow: which opted-in
 * package (if any) the path is inside, and whether it is inside that
 * package's @types twin instead. A path with no node_modules segment can
 * still be an opted-in WORKSPACE package's real home (the symlinked
 * install's realpath — loadProgram registers those before the host is
 * created, so probes along the package's internal relative edges hide the
 * declaration twins too). */
function shadowTargetOf(path: string): { pkg: string; viaTypes: boolean } | null {
  const norm = path.split("\\").join("/");
  const idx = norm.lastIndexOf("/node_modules/");
  if (idx === -1) {
    const ws = workspacePackageOfPath(norm);
    return ws !== null && activePackages.has(ws) ? { pkg: ws, viaTypes: false } : null;
  }
  const rest = norm.slice(idx + "/node_modules/".length);
  const parts = rest.split("/");
  const first = parts[0] ?? "";
  const dirName = first.startsWith("@") ? `${first}/${parts[1] ?? ""}` : first;
  if (activePackages.has(dirName)) {
    /* An opted-in package first seen through a node_modules path may be a
     * WORKSPACE SYMLINK whose realpath escapes node_modules — and the
     * host reads file CONTENT at realpaths, where nothing path-shaped
     * marks the package. The entry-anchored probe in loadProgram misses
     * nested realms (a monorepo driver outside every package realm), so
     * the shadow registers the realpath the moment resolution touches the
     * symlink — always before any content read along it. */
    registerWorkspaceRealpath(dirName, `${norm.slice(0, idx)}/node_modules/${dirName}`);
    return { pkg: dirName, viaTypes: false };
  }
  if (first === "@types") {
    const mangled = parts[1] ?? "";
    for (const pkg of activePackages) {
      if (mangledTypesName(pkg) === mangled) return { pkg, viaTypes: true };
    }
  }
  return null;
}

/** The opted-in package.json transform, applied identically in BOTH
 * resolution worlds (the tsgo host's fs shadow and resolve.ts):
 *   1. every types claim goes — the top-level "types"/"typings" fields
 *      and every "types"/"typings" condition key inside "exports"
 *      (recursively; condition objects nest) — so resolution lands on
 *      runtime source;
 *   2. a package-authored "js-rust" condition is hoisted into the standard
 *      import/require conditions understood by the TypeScript resolver. The
 *      runtime resolver already includes "js-rust" in its condition set;
 *      this rewrite makes the checker join that same portable source graph;
 *   3. CJS-first: a condition object carrying BOTH "import" and "require"
 *      has its "import" value REWRITTEN to the "require" target. The
 *      import-side of a wrapper-style dual (commander's esm.mjs) is pure
 *      name plumbing over the CJS implementation — `export const {…} =
 *      cjsDefault`, a re-export shape with no static lowering — while the
 *      CJS side engages the compiler's richest machinery (the CJS lexer
 *      link check, export-identity analysis, require discipline).
 *      Behavior is identical for wrapper duals (both sides evaluate the
 *      same CJS module); genuinely dual-BEHAVIOR packages are outside the
 *      pilot's supported surface — the differential contract gates every
 *      opted-in package. Import-only (pure ESM) packages are untouched
 *      and compile as native ES modules. */
export function npmStaticTransformPkgJson(pkg: Record<string, unknown>): void {
  delete pkg["types"];
  delete pkg["typings"];
  const transform = (v: unknown): void => {
    if (v === null || typeof v !== "object") return;
    if (Array.isArray(v)) {
      for (const item of v) transform(item);
      return;
    }
    const obj = v as Record<string, unknown>;
    delete obj["types"];
    delete obj["typings"];
    const hoistCondition = (condition: "js-rust" | "node"): void => {
      if (obj[condition] === undefined) return;
      const entries = Object.entries(obj);
      for (const k of Object.keys(obj)) delete obj[k];
      for (const [k, val] of entries) {
        if (k !== condition) {
          if (!(k in obj)) obj[k] = val;
          continue;
        }
        const inner: Record<string, unknown> =
          typeof val === "string"
            ? { import: val, require: val }
            : val !== null && typeof val === "object" && !Array.isArray(val)
              ? (val as Record<string, unknown>)
              : {};
        for (const [ik, iv] of Object.entries(inner)) {
          if (!(ik in obj)) obj[ik] = iv;
        }
      }
    };
    // 0. The package-authored "js-rust" condition HOISTS for the checker.
    //    Only opted-in packages pass through this transform, so ordinary
    //    TypeScript/Node consumers continue to resolve their normal entry.
    hoistCondition("js-rust");
    // 1. The "node" condition HOISTS: Node's runtime resolution matches it
    //    (yaml's `{ types, node: "./dist/index.js", default: "./browser/
    //    index.js" }` runs the node dist; the browser dist is a DIFFERENT
    //    artifact), while the bundler condition set both resolution worlds
    //    use ({types, import, default}) would fall through to "default".
    //    The node target splices in AT ITS KEY POSITION — a string emits
    //    under import+require (either matcher finds it there), an object's
    //    entries splice inline — earlier real keys keep winning, exactly
    //    Node's first-match-in-key-order rule.
    hoistCondition("node");
    if (obj["import"] !== undefined && obj["require"] !== undefined) {
      obj["import"] = obj["require"];
    }
    for (const value of Object.values(obj)) transform(value);
  };
  if (pkg["exports"] !== undefined) transform(pkg["exports"]);
}

/** npmStaticTransformPkgJson over a package.json TEXT (the fs shadow's
 * form). Malformed documents pass through untouched — resolution reports
 * them exactly as it always did. */
function npmStaticTransformPkgJsonText(text: string): string {
  let doc: unknown;
  try {
    doc = JSON.parse(text);
  } catch {
    return text;
  }
  if (doc === null || typeof doc !== "object" || Array.isArray(doc)) return text;
  npmStaticTransformPkgJson(doc as Record<string, unknown>);
  return JSON.stringify(doc);
}

/** True for declaration-file names (the claims the opted-in resolution
 * must not see). */
function isDeclarationFileName(path: string): boolean {
  return /\.d\.(ts|mts|cts)$/.test(path) || path.endsWith(".d.json.ts");
}

function isNodeModulesPathNorm(path: string): boolean {
  return path.split("\\").join("/").includes("/node_modules/");
}

export interface NpmStaticFsShadow {
  /** Shadowed CONTENT for a real path (the types-stripped package.json),
   * or undefined (no shadow — fall through). */
  readFile: (path: string) => string | undefined;
  /** Compiler-owned declaration copies, separate from runtime resolution. */
  fileExists: (path: string) => boolean;
  /** True when the path must not exist for the type-checker's resolution
   * (an opted-in package's shipped .d.ts, or its @types twin whole). */
  hideFile: (path: string) => boolean;
}

/** The virtual-FS shadow loadProgram hands the tsgo host — null when the
 * flag is off, so flagless compiles keep the exact host behavior. */
export function npmStaticFsShadow(): NpmStaticFsShadow | null {
  if (!npmStaticActive()) return null;
  const types = new RuntimeTypeBridge();
  return {
    fileExists: (path) => types.fileExists(path),
    readFile: (path) => {
      const virtual = types.readFile(path);
      if (virtual !== undefined) return virtual;
      const target = shadowTargetOf(path);
      /* Expanding admitted JS must not infer non-admitted implementations.
       * A package's types metadata does not prove that this runtime path
       * has a reachable declaration (exports can hide it). Resolution still
       * reads reachable declarations normally; runtime JS uses the existing
       * any surface that flagless imports have at depth zero. */
      if (!target) {
        if (
          /\.(?:js|cjs|mjs)$/.test(path) && isNodeModulesPathNorm(path)
        ) {
          return "module.exports = (() => { let u; return u; })();\n";
        }
        return undefined;
      }
      if (target.viaTypes) return undefined;
      if (path.endsWith("/package.json") || path.endsWith("\\package.json")) {
        try {
          const source = trackedReadFile(path);
          return source === null ? undefined : npmStaticTransformPkgJsonText(source);
        } catch {
          return undefined;
        }
      }
      // Bundler-emitted CJS files get their export surface respelled in
      // the plain CJS both worlds model (npm-static-rewrite.ts) — the ONE
      // program serves checker and lowering, so the rewrite is the text
      // everywhere downstream (statement walks, the CJS lexer link check,
      // diagnostics rendering; original line offsets survive by
      // construction). A `degrade` answer (a __toESM interop construct the
      // recognizers cannot finish) marks the PACKAGE an offender with the
      // reason — the fallback loop islands it, never a failed build — and
      // the file serves untouched for the doomed load.
      if (path.endsWith(".js") || path.endsWith(".cjs") || path.endsWith(".mjs")) {
        const hit = rewriteCache.get(path);
        if (hit !== undefined) return hit ?? undefined;
        let rewritten: string | null = null;
        try {
          const source = trackedReadFile(path);
          if (source !== null) {
            const answer = rewriteBundlerCjsExports(source, path);
            if (answer !== null && typeof answer === "object") {
              reportNpmStaticOffender(target.pkg, process.env["JS_RUST_TRACE_FENCE"] ? `${answer.degrade} [${path}]` : answer.degrade);
            } else {
              // Project only declarations matched to this runtime file by loadProgram.
              // Each pass reads the output of the previous one so its offsets apply.
              const normalized = path.split("\\").join("/");
              const overloads = declarationOverloads.get(normalized);
              const properties = declarationProperties.get(normalized);
              let text = answer ?? source;
              if (overloads !== undefined) {
                text = applyNpmStaticDeclarationOverloads(path, text, overloads)?.text ?? text;
              }
              if (properties !== undefined) {
                text = applyNpmStaticDeclarationProperties(path, text, properties)?.text ?? text;
              }
              rewritten = path.endsWith(".cjs") ? (text === source ? null : text) : types.append(path, text, target.pkg);
            }
          }
        } catch {
          rewritten = null; // unreadable/unparseable: fall through untouched
        }
        rewriteCache.set(path, rewritten);
        return rewritten ?? undefined;
      }
      return undefined;
    },
    hideFile: (path) => {
      if (types.fileExists(path)) return false;
      const target = shadowTargetOf(path);
      if (!target) return false;
      if (target.viaTypes) return true; // the @types twin hides whole
      return isDeclarationFileName(path);
    },
  };
}

/* ── auto-detection (--npm-static=auto) ─────────────────────────────────
 * AUTO accepts executable JS inference, own declarations, or
 * identity/version-matched @types. Eligibility only authorizes an attempt;
 * runtime JS must be readable
 * (unminified: real lines, ordinary executable-code density), and the source shows
 * no build-transform markers (a bundled/transpiled dist is not the code
 * the author checked). Best-effort: a package that slips through and
 * fails preflight falls back to the island like any offender. */

/* Only a bundler RUNTIME disqualifies now: webpack's module registry has
 * no static story (the graph lives in numbered closures). The tsc/babel
 * __esModule stamp and esbuild's helper preambles used to disqualify too,
 * but the bundler-emitted CJS export rewrite (npm-static-rewrite.ts)
 * types the getter-table shapes and the offender attribution degrades a
 * package whose surface still breaks its consumers — so those bundles are
 * worth ATTEMPTING: eligible when the source and unminified criteria hold,
 * gracefully per-package-degraded when the attempt fails. */
const TRANSFORM_MARKERS = ["__webpack_require__"];

function hasTransformMarkers(source: string): boolean {
  return TRANSFORM_MARKERS.some((m) => source.includes(m));
}

/** Auto-mode eligibility for one candidate package: `typesFile` is what
 * the ordinary (types-first) resolution answered for the import,
 * `jsEntry` is the runtime-source resolution (JS or executable TS).
 * Returns null when eligible, else the human-readable reason it is not. */
export function npmStaticIneligibleReason(
  pkgName: string,
  typesFile: string,
  jsEntry: string | null,
  allowRuntimeInference = false,
): string | null {
  if (jsEntry === null) return "no runtime JS entry resolves";
  if (npmPackageNameOf(typesFile) !== pkgName) {
    const reason = thirdPartyDeclarationReason(pkgName, typesFile, jsEntry);
    if (reason !== null) return reason;
  }
  if (!/\.d\.(ts|mts|cts)$/.test(typesFile) && !isTsSourceFileName(typesFile) &&
    !(allowRuntimeInference && isJsSourceFileName(typesFile))) {
    return "it ships no own .d.ts declaration surface";
  }
  const source = trackedReadFile(jsEntry);
  if (source === null) return `its runtime entry ${jsEntry} cannot be read`;
  if (!looksUnminified(source, jsEntry)) return "its shipped JS looks minified";
  if (hasTransformMarkers(source)) {
    return "its shipped JS carries build-transform markers (bundled/transpiled dist)";
  }
  return null;
}
