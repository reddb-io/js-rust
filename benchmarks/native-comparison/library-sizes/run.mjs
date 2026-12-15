import {
  existsSync,
  readdirSync,
  readFileSync,
  writeFileSync,
  mkdirSync,
  copyFileSync,
  realpathSync,
  mkdtempSync,
  unlinkSync,
  rmdirSync,
  statSync,
} from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve, dirname, basename, toNamespacedPath } from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../..");
const limiter = join(repo, "scripts/run-resource-limited.mjs");
const cases = ["raffel", "recker", "axios", "express", "lodash-array", "protobufjs", "ms", "cookie"];
const [scratch, driverArg, nodeArg, bunArg, raffelArg, reckerArg, ...selected] = process.argv.slice(2);
if (![scratch, driverArg, nodeArg, bunArg, raffelArg, reckerArg].every(Boolean))
  throw new Error(
    "Usage: node run.mjs <scratch> <js-rust.exe> <node26.exe> <bun.exe> <raffel> <recker> [cases...]",
  );
assert.equal(process.platform, "win32");
assert.equal(process.versions.node.split(".")[0], "24");
const [driver, node26, bun, raffel, recker] = [driverArg, nodeArg, bunArg, raffelArg, reckerArg].map(
  (p) => resolve(p),
);
for (const path of [driver, node26, bun]) assert.ok(existsSync(path), "Missing executable " + path);
const work = resolve(scratch),
  root = join(work, "inputs"),
  out = join(work, "artifacts");
if (!existsSync(work)) mkdirSync(work, { recursive: true });
assert.ok(readdirSync(work).length === 0, "Use an empty directory for each run");
const names = selected.length ? selected : cases;
for (const name of names) assert.ok(cases.includes(name), "Unknown benchmark " + name);
const applications = { raffel: resolve(raffel), recker: resolve(recker) };
const env = {
  ...process.env,
  LOG_FORMAT: "json",
  NODE_ENV: "production",
  NO_COLOR: "1",
  TSX_DISABLE_CACHE: "1",
  JS_RUST_TRACE_PHASES: "1",
  CARGO_BUILD_JOBS: "1",
  JS_RUST_LIMIT_MEMORY: "4G",
  CARGO_PROFILE_RELEASE_OPT_LEVEL: "z",
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS: "64",
  JS_RUST_NATIVE_CARGO_TARGET_DIR: join(work, "native-programs"),
  JS_RUST_TRANSLATION_CACHE: "1",
};
delete env.CARGO_PROFILE_RELEASE_LTO;
delete env.NODE_PATH;
delete env.FORCE_COLOR;
delete env.NODE_OPTIONS;
mkdirSync(root, { recursive: true });
const sha = (buf) => createHash("sha256").update(buf).digest("hex");
function run(cmd, args, cwd, check = false, limited = false) {
  const start = performance.now();
  const res = spawnSync(
    limited ? process.execPath : cmd,
    limited ? [limiter, "--", cmd, ...args] : args,
    {
      cwd,
      env: check ? { ...env, PATH: "" } : env,
      windowsHide: true,
      timeout: limited ? undefined : 120000,
      maxBuffer: 32 * 1024 * 1024,
    },
  );
  return {
    status: res.status,
    seconds: +((performance.now() - start) / 1000).toFixed(3),
    error: res.error?.message,
    stdout: (res.stdout ?? "").toString(),
    stderr: (res.stderr ?? "").toString(),
  };
}
const record = (dir, file, value) =>
  writeFileSync(join(dir, file + ".json"), JSON.stringify(value, null, 2) + "\n");
function checkStandalone(dir, refs, exe, title, args) {
  const isolated = mkdtempSync(join(tmpdir(), "js-rust-isolation-"));
  const empty = join(isolated, "empty");
  const copy = join(isolated, basename(exe));
  mkdirSync(empty);
  try {
    copyFileSync(exe, copy);
    return args.map((argv, i) => measure(dir, refs[i], copy, title + i, argv, empty));
  } finally {
    if (existsSync(copy)) unlinkSync(copy);
    rmdirSync(empty);
    rmdirSync(isolated);
  }
}
function measure(dir, ref, exe, title, argv, empty) {
  const r = run(exe, argv, empty, true);
  const match =
    ref.status === 0 && r.status === 0 && ref.stdout === r.stdout && ref.stderr === r.stderr && !r.error;
  record(dir, title, { ...r, match });
  return { ok: match, exit: r.status, outputHash: sha(r.stdout) };
}
for (const f of [
  "package.json",
  "package-lock.json",
  "web.json",
  ...cases.filter((n) => !applications[n]).map((n) => n + ".cjs"),
]) {
  copyFileSync(join(here, "inputs", f), join(root, f));
}
const npm = join(dirname(process.execPath), "node_modules/npm/bin/npm-cli.js");
const install = run(
  process.execPath,
  [npm, "ci", "--no-fund", "--no-audit", "--ignore-scripts", "--include=optional", "--include=dev"],
  root,
  false,
  true,
);
if (install.status !== 0) throw Error(install.stderr);
const { build } = createRequire(join(root, "package.json"))("esbuild");
// The native driver names each Cargo workspace after its canonical input path
// (crates.rs). These indices are specific to the two pinned application graphs.
const reducedOptimization = { raffel: [0, 9], recker: [0, 10] };
function configureCrates(input, parts) {
  const id = run(
    "python",
    [
      "-c",
      "import sys,blake3; print(blake3.blake3(sys.argv[1].encode()).hexdigest()[:20])",
      toNamespacedPath(realpathSync.native(input)),
    ],
    work,
  );
  assert.match(id.stdout.trim(), /^[a-f0-9]{20}$/, id.stderr || "Unable to compute Cargo graph ID");
  const base = "js_app_" + id.stdout.trim();
  const configDir = join(env.JS_RUST_NATIVE_CARGO_TARGET_DIR, "graphs-v1", base, ".cargo");
  mkdirSync(configDir, { recursive: true });
  writeFileSync(
    join(configDir, "config.toml"),
    parts
      .map((i) => "[profile.release.package." + base + "_p" + i + "]\nopt-level=0\ncodegen-units=16\n")
      .join(""),
  );
  return join(configDir, "..", "Cargo.toml");
}
const report = [];
for (const name of names) {
  const dir = join(out, name);
  mkdirSync(dir, { recursive: true });
  const app = applications[name];
  console.log("Measuring", name);
  const project = app || join(root, "node_modules", name === "lodash-array" ? "lodash" : name);
  const pkg = JSON.parse(readFileSync(join(project, "package.json")));
  const input = app
    ? join(app, name === "raffel" ? "src/mcp/cli.ts" : "src/cli/bootstrap.ts")
    : join(root, name + ".cjs");
  const args = app ? [["--help"], name === "raffel" ? ["--version"] : ["version", "short"]] : [[]];
  const bundle = join(dir, "packed.cjs");
  const refs = args.map((argv, i) => {
    const r = run(process.execPath, [...(app ? ["--import", "tsx"] : []), input, ...argv], app || root);
    record(dir, "reference" + i, r);
    assert.equal(r.status, 0, r.stderr);
    return r;
  });
  const result = {
    name,
    version: pkg.version,
    input,
    args,
    ref: refs.map((r) => ({ exit: r.status, outputHash: sha(r.stdout) })),
  };
  try {
    const packed = await build({
      entryPoints: [input],
      bundle: true,
      platform: "node",
      format: "cjs",
      target: "node24",
      outfile: bundle,
      metafile: true,
      logLevel: "silent",
      legalComments: "inline",
      absWorkingDir: root,
      ...(app
        ? {
            define: { "import.meta.url": "__app_url" },
            banner: { js: 'var __app_url = require("node:url").pathToFileURL(process.execPath).href;' },
          }
        : {}),
      plugins: [
        {
          name: "static-package-version",
          setup(b) {
            // Standalone binaries have no sibling package.json. Inline only the
            // version read at startup, using metadata from this exact checkout.
            b.onLoad({ filter: /[/\\]policy[/\\](co-located[/\\])?loader\.ts$/ }, ({ path }) => {
              const source = readFileSync(path, "utf8");
              if (!source.includes("const requireAjv = createRequire(import.meta.url)")) return;
              return {
                contents: source
                  .replace("const requireAjv = createRequire(import.meta.url)", "")
                  .replace("requireAjv('ajv')", "require('ajv')"),
                loader: "ts",
              };
            });
            b.onLoad({ filter: /[/\\]mcp[/\\]version\.ts$/ }, ({ path }) => {
              if (resolve(path) !== resolve(raffel, "src/mcp/version.ts")) return;
              const src = readFileSync(path, "utf8");
              if (!src.includes("export const MCP_VERSION = readVersion()"))
                throw Error("unexpected version loader");
              const v = JSON.parse(readFileSync(join(raffel, "package.json"))).version;
              return { contents: "export const MCP_VERSION = " + JSON.stringify(v), loader: "ts" };
            });
          },
        },
      ],
    });
    record(dir, "meta", packed.metafile);
    result.warnings = packed.warnings.map((w) => w.text);
    const files = Object.entries(packed.metafile.inputs);
    result.inputs = files.length;
    result.sourceBytes = files.reduce((s, [key, i]) => s + i.bytes, 0);
    result.userBytes = files
      .filter(([key]) => !key.replaceAll("\\", "/").split("/").includes("node_modules"))
      .reduce((s, [key, i]) => s + i.bytes, 0);
    result.bundleBytes = statSync(bundle).size;
    for (const [key, cmd] of [
      ["node", node26],
      ["bun", bun],
    ]) {
      const exe = join(dir, key + ".exe");
      const config = join(dir, "sea.json");
      const cfg = {
        main: bundle,
        mainFormat: "commonjs",
        output: exe,
        disableExperimentalSEAWarning: true,
        useCodeCache: false,
      };
      if (key === "node") writeFileSync(config, JSON.stringify(cfg));
      const build = run(
        cmd,
        key === "node"
          ? ["--build-sea", config]
          : [
              "build",
              bundle,
              "--compile",
              ...(name === "raffel" ? ["--external", "esbuild"] : []),
              "--outfile",
              exe,
              "--no-compile-autoload-dotenv",
              "--no-compile-autoload-bunfig",
            ],
        dir,
        false,
        true,
      );
      record(dir, key + ".build", build);
      if (build.status !== 0) {
        result[key] = { error: build.error || build.stderr.slice(0, 360) };
        continue;
      }
      result[key] = {
        bytes: statSync(exe).size,
        buildSeconds: build.seconds,
        checks: checkStandalone(dir, refs, exe, key, args),
      };
    }
  } catch (e) {
    result.error = String(e).slice(0, 460);
  }

  const flags = ["--no-engine", "--crate-bytes", "2300000", "--release"];
  if (app) flags.push("--project", join(app, "tsconfig.json"));
  if (name === "axios") flags.push("--project", join(root, "web.json"));
  if (name === "raffel") flags.push("--env-default", "LOG_FORMAT=json");
  const nativeExe = join(dir, "rust-size.exe");
  const manifest = app && configureCrates(input, reducedOptimization[name]);
  if (app) env.CARGO_PROFILE_RELEASE_LTO = "off";
  else delete env.CARGO_PROFILE_RELEASE_LTO;
  const rust = run(resolve(driver), ["build", input, ...flags, "--out", nativeExe], repo, false, true);
  record(dir, "rust.build", rust);
  if (rust.status === 0) {
    if (app)
      assert.ok(existsSync(manifest), "Shared crate profile did not target the generated workspace");
    const meta = JSON.parse(rust.stdout);
    assert.equal(meta.engine, "none");
    assert.equal(meta.semanticDiagnosticsAccepted, false);
    assert.equal(meta.externalFfi, false);
    result.rust = {
      bytes: statSync(nativeExe).size,
      lto: env.CARGO_PROFILE_RELEASE_LTO ?? "default",
      overrides: app ? { parts: reducedOptimization[name], optLevel: 0, codegenUnits: 16 } : null,
      buildSeconds: rust.seconds,
      peakMiB: Number(rust.stderr.match(/job peak ([0-9.]+) MiB/)?.[1]),
      checks: checkStandalone(dir, refs, nativeExe, "rust", args),
    };
  } else {
    result.rust = {
      peakMiB: Number(rust.stderr.match(/job peak ([0-9.]+) MiB/)?.[1]),
      error:
        rust.error ||
        rust.stderr.split("\n").find((l) => l.match(/JSRN|error TS[0-9]+|panicked|^error/)) ||
        rust.stderr.slice(-384),
    };
    const projectArgs = app
      ? ["--project", join(app, "tsconfig.json")]
      : name === "axios"
        ? ["--project", join(root, "web.json")]
        : [];
    const diagnostic = run(
      resolve(driver),
      [
        "diagnose",
        input,
        ...projectArgs,
        "--linked",
        "--max-units",
        "10000",
        "--out",
        join(dir, "diagnostics.json"),
      ],
      repo,
      false,
      true,
    );
    record(dir, "diagnostic-run", diagnostic);
  }
  const row = {
    name,
    version: pkg.version,
    sourceBytes: result.sourceBytes,
    bundleBytes: result.bundleBytes,
  };
  for (const lane of ["node", "bun", "rust"]) {
    const item = result[lane];
    const valid = item?.checks?.length === args.length && item.checks.every((c) => c.ok);
    row[lane] = valid ? item.bytes : null;
    if (!valid) process.exitCode = 1;
  }
  record(dir, "sizes", result);
  report.push(row);
  record(out, "results", report);
  console.table([row]);
}
