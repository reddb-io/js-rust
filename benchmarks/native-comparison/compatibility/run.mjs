// Run from the repository root with an absolute path to the built compiler.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [compiler, destination, ...requested] = process.argv.slice(2);
if (!compiler || !destination) throw Error("Expected compiler and output directory");
const driver = resolve(compiler);
const recordProfiles = requested[0] === "--record-functions";
if (recordProfiles) requested.shift();
const cases = fileURLToPath(new URL("./cases/", import.meta.url));
const out = resolve(destination);
const names = JSON.parse(readFileSync(join(cases, "cases.json")));
const reuse = requested[0] === "--function-profile" ? requested.splice(0, 2) : null;
if (reuse && (reuse.length !== 2 || requested.length !== 1 || recordProfiles || requested[0] === "--linked")) {
  throw Error("Use --function-profile <json> with one case");
}
const additional = ["axios-local", "express-local", "ajv-values"];
const only = requested.length === 1 && requested[0] === "--linked"
  ? JSON.parse(readFileSync(new URL("./results-current.json", import.meta.url)))
      .filter(result => result.bytes > 0).map(result => result.name)
  : requested;
if (requested.length && !only.length) throw Error("Empty selection");
if (only.some(n => !names.includes(n) && !additional.includes(n))) throw Error("Unknown case");
mkdirSync(out, { recursive: true });
const env = {
  ...process.env,
  JS_RUST_LIMIT_MEMORY: process.env.JS_RUST_LIMIT_MEMORY ?? "3800M",
  CARGO_BUILD_JOBS: "1", NODE_ENV: "production", NO_COLOR: "1",
  CDK_DISABLE_VERSION_CHECK: "1", CDK_DISABLE_CLI_TELEMETRY: "1",
  AWS_EC2_METADATA_DISABLED: "true", AWS_REGION: "us-east-1",
};
for (const key of ["NODE_PATH", "NODE_OPTIONS", "FORCE_COLOR", "JS_RUST_TRACE_EXPRESSIONS"]) delete env[key];
const run = (cmd, args, overrides) => spawnSync(process.execPath, ["scripts/run-resource-limited.mjs", "--", cmd, ...args],
  { encoding: "utf8", maxBuffer: 32 * 1024 * 1024, env: { ...env, ...overrides }, windowsHide: true });
const clean = value => value.replaceAll("\\", "/").replaceAll(cases.replaceAll("\\", "/"), "").replaceAll(out.replaceAll("\\", "/"), "<out>");
const results = [];
for (const name of only.length ? only : names) {
  if (name === "aws-cdk") {
    // Add an extension to a byte-identical copy of the extensionless CLI.
    const bin = join(cases, "node_modules/aws-cdk/bin/cdk");
    copyFileSync(bin, bin + ".cjs");
  }
  const entry = join(cases, name + (existsSync(join(cases, name + ".mjs")) ? ".mjs" : ".cjs"));
  const project = join(cases, name + ".config.json");
  const config = existsSync(project) ? ["--project", project] : [];
  const ref = run(process.execPath, [entry]);
  // Always keep the uninstrumented Node oracle above as the reference.
  const extra = [];
  let samples = 0;
  if (reuse) {
    const profile = resolve(reuse[1]);
    samples = JSON.parse(readFileSync(profile, "utf8")).length;
    extra.push("--function-profile", profile);
  } else if (recordProfiles) {
    const profile = join(out, name + ".functions.json");
    if (existsSync(profile)) throw Error("Choose a fresh output directory for recording");
    const preload = resolve("scripts/record-function-profile.cjs");
    const training = run(process.execPath, ["--require", preload, entry], { JS_RUST_FUNCTION_PROFILE_OUT: profile });
    if (training.status !== 0) throw Error("Profile recording failed for " + name + ": " + training.stderr);
    if (existsSync(profile)) {
      samples = JSON.parse(readFileSync(profile, "utf8")).length;
      extra.push("--function-profile", profile);
    }
  }
  const target = join(out, name + (process.platform === "win32" ? ".exe" : ""));
  const build = run(driver, ["build", entry, ...config, ...extra, "--no-engine", "--compact", "--out", target]);
  const log = build.stderr;
  writeFileSync(join(out, name + ".log"), log + build.stdout);
  const error = clean(log.split("\n").find(s => /JSRN|error TS[0-9]+|panicked|^error/.test(s)) || log.slice(-252)).trim();
  const result = { name, status: "build-error", peakMiB: Number(log.match(/job peak ([0-9.]+) MiB/)?.[1]) || null };
  if (samples) result.functionSamples = samples;
  if (build.status !== 0) {
    result.error = error.slice(0, 350);
  } else {
    const meta = JSON.parse(build.stdout);
    if (meta.engine !== "none" || meta.externalFfi || meta.semanticDiagnosticsAccepted || !meta.compact || meta.packed) throw Error("Unexpected build mode");
    result.bytes = statSync(target).size;
    const hash = createHash("sha256");
    for await (const chunk of createReadStream(target)) hash.update(chunk);
    result.sha256 = hash.digest("hex");
    const temp = mkdtempSync(join(tmpdir(), "scriptc-case-"));
    try {
      const copy = join(temp, process.platform === "win32" ? "app.exe" : "app");
      copyFileSync(target, copy);
      const cwd = join(temp, "empty");
      mkdirSync(cwd);
      const actual = spawnSync(copy, [], { env: { ...env, PATH: "" }, cwd, encoding: "utf8", timeout: 60000, windowsHide: true });
      const expectedErr = ref.stderr.replace(/js-rust Windows job peak [^\n]+\n$/, "");
      result.status = ref.status !== 0 ? "reference-error"
        : actual.status !== 0 ? "runtime-error"
        : ref.stdout === actual.stdout && expectedErr === actual.stderr ? "pass" : "mismatch";
      if (result.status !== "pass") {
        const info = { expected: [ref.status, ref.stdout, expectedErr], actual: [actual.status, actual.stdout, actual.stderr, actual.error?.message] };
        writeFileSync(join(out, name + ".diff.json"), JSON.stringify(info, null, 2));
        result.error = clean(actual.error?.message || actual.stderr || "Different output").trim().slice(0, 260);
      }
    } finally {
      rmSync(temp, { recursive: true, force: true });
    }
  }
  if (ref.status !== 0) result.referenceExit = ref.status;
  results.push(result);
  console.log(name, result.status, result.bytes ?? "", result.peakMiB, result.error?.slice(0, 108) ?? "");
  writeFileSync(join(out, "results.json"), JSON.stringify(results, null, 2) + "\n");
}
