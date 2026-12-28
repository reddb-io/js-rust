import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { afterEach, expect, test } from "vitest";
import { nativeHelperForTarget, WASM32_WASI_TARGET } from "../../compiler/src/backend/targets.js";

const execFileAsync = promisify(execFile);
const require = createRequire(import.meta.url);
const repoRoot = join(import.meta.dirname, "../../..");
const cliEntry = join(repoRoot, "packages/cli/src/main.ts");
const tsxLoader = join(dirname(require.resolve("tsx/package.json")), "dist/loader.mjs");
const helperSpec = nativeHelperForTarget(WASM32_WASI_TARGET);
const helperPackage = helperSpec === null ? null : require.resolve(`${helperSpec.packageName}/package.json`);
const helper = helperPackage === null ? null : join(
  dirname(helperPackage), "bin", process.platform === "win32" ? "js-rust-llvm-codegen.exe" : "js-rust-llvm-codegen",
);
const runtimePackage = require.resolve("@reddb-io/js-rust-runtime-wasm32-wasi/package.json");
const runtimeManifest = join(dirname(runtimePackage), "runtime-pack.json");
const supported = helper !== null && existsSync(helper) && existsSync(runtimeManifest);
const dirs: string[] = [];

afterEach(async () => {
  await Promise.all(dirs.splice(0).map((path) => rm(path, { recursive: true, force: true })));
});

test.runIf(supported)("WASI helper object plus runtime pack builds and runs without JS_RUST_CC", async () => {
  const dir = await mkdtemp(join(tmpdir(), "js-rust-wasi-runtime-pack-"));
  dirs.push(dir);
  const output = join(dir, "hello.wasm");
  const zigCache = join(dir, "zig-cache");
  await expect(execFileAsync(process.execPath, [
    "--import", tsxLoader, cliEntry, "run", join(repoRoot, "tests/corpus/001-hello.ts"), "--backend", "llvm", "-o", output,
  ], {
    env: {
      ...process.env,
      JS_RUST_TARGET: "wasm32-wasi",
      JS_RUST_NO_CACHE: "1",
      JS_RUST_LEGACY_C_PIPELINE: "0",
      ZIG_GLOBAL_CACHE_DIR: join(zigCache, "global"),
      ZIG_LOCAL_CACHE_DIR: join(zigCache, "local"),
    },
    encoding: "utf8",
  })).resolves.toMatchObject({ stdout: "hello world\n" });
});

test.runIf(supported)("switching WASI LLVM and native C builds preserves both translation units", async () => {
  const dir = await mkdtemp(join(tmpdir(), "js-rust-wasi-native-output-"));
  dirs.push(dir);
  const entry = join(dir, "hello.ts");
  const outDir = join(dir, ".js-rust");
  const nativeEnv = { ...process.env };
  delete nativeEnv.JS_RUST_TARGET;
  const wasiEnv = { ...nativeEnv, JS_RUST_TARGET: "wasm32-wasi" };
  const build = (args: string[], env: NodeJS.ProcessEnv) => execFileAsync(process.execPath, [
    "--import", tsxLoader, cliEntry, "build", entry, ...args,
  ], { env, maxBuffer: 4 * 1024 * 1024 });
  await writeFile(entry, 'console.log("hello");\n');

  await build(["--backend=llvm"], wasiEnv);
  const llvm = await readFile(join(outDir, "hello.ll"));
  const wasm = await readFile(join(outDir, "hello.wasm"));
  await build(["--backend=c", "--keep-c"], nativeEnv);
  const c = await readFile(join(outDir, "hello.c"));
  expect(await readFile(join(outDir, "hello.ll"))).toEqual(llvm);
  expect(await readFile(join(outDir, "hello.wasm"))).toEqual(wasm);

  await build(["--backend=llvm"], wasiEnv);
  expect(await readFile(join(outDir, "hello.c"))).toEqual(c);
});
