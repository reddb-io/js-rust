# Standalone library sizes on Windows x64

On December 15, 2026, Node SEA and Bun produced eight verified executables each. The js-rust compiler at `8af788bd420f09ccde4328a26a7b4fd87422180c` produced six with no JavaScript engine. All 22 executables passed the 28 checks below after relocation. The four smaller native executables used 83.0–90.3% less space than Node SEA. The two CLI executables used 92.3% and 226.6% more space.

## Measurements

The table uses MiB (1,048,576 bytes). [Exact results](results.json) include each file size in bytes, reference output hashes, dependency input counts, build profiles and the failed optimization attempts. A dash means the native build failed before producing an executable.

| Entry | Inputs | JS bundle | Node SEA | Bun | js-rust | Checks per executable |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Raffel MCP 1.1.112 | 15.6692 | 14.6287 | 109.93 | 124.28 | 211.45 | Help and version |
| Recker 1.0.103 | 9.4813 | 6.8707 | 102.17 | 123.38 | 333.70 | Help and short version |
| Axios 1.13.6 | 0.4237 | 0.4243 | 95.73 | 110.47 | — | Client creation, URL composition and error check |
| Express 5.1.0 | 0.9730 | 1.1494 | 96.45 | 111.21 | — | App configuration and route registration |
| protobuf.js 7.6.5 | 0.3395 | 0.2195 | 95.52 | 110.24 | 16.25 | Schema parsing and binary read/write |
| Lodash 4.17.23 | 0.0172 | 0.0119 | 95.32 | 110.04 | 9.73 | Direct imports of sum and chunk |
| cookie 0.7.2 | 0.0079 | 0.0056 | 95.31 | 110.03 | 9.58 | Parse and serialize |
| ms 2.1.3 | 0.0030 | 0.0031 | 95.31 | 110.03 | 9.28 | Parse and format durations |

The input size sums esbuild's input metadata for each entry, including dependencies. The bundle column measures unminified CommonJS from esbuild 0.27.4, targeting Node 24. Node 26.14.0 packages this file with `--build-sea` and code caching disabled. Bun 1.4.5 uses `build --compile` on the same file. These executables include their respective runtimes. The js-rust lane takes the original entry and linked dependencies, compiles them to Rust, and requires engine-free metadata with no external FFI or accepted semantic errors. The executable columns measure logical file lengths without caches, source, extra debug files or intermediate build files. These numbers describe individual deployments. Multiple applications installed together could share a runtime.

The reference uses Node 24.15.0 with tsx for the TypeScript CLIs. For each check, a copy of the executable ran alone in a temporary directory with an empty working directory and an empty PATH. Its exit status, stdout and stderr had to match the source run exactly. The cases only exercise the listed operations. They establish neither throughput nor full API coverage. No HTTP traffic, template rendering, server workloads or documentation builds were exercised.

The CLI bundles resolve `import.meta.url` relative to the executable. For Raffel, the bundler exposes an existing Ajv import directly to esbuild and inlines the checkout's package version because a neighboring package.json is unavailable. The Bun build leaves an optional esbuild reference external. The js-rust invocation sets a default JSON log format for Raffel. The source runs and all packaged runs use the same production environment.

## Memory and size

The Windows job limit was set to 4 GiB, with one build and one Cargo worker at a time. Rust 1.98.0 used `--release --no-engine --crate-bytes 2300000`, size optimization (`z`) and 64 codegen units. Both CLI builds disabled LTO. Raffel's shared crate exhausted memory with and without LTO. Subsequent failed attempts reported 4,097.9 MiB for Raffel and 4,101.6 MiB for Recker, exceeding the target. The final CLI builds used a mixed release profile with optimization level 0 and 16 codegen units for parts 0 and 9 of Raffel and parts 0 and 10 of Recker. The overrides belong to this benchmark's pinned graphs only.

| CLI | Development MiB | Mixed release MiB | Final job peak MiB | Cargo units reused | Cargo units built | PE .text MiB | PE .rdata MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Raffel | 386.08 | 211.45 | 1,837.8 | 41 | 13 | 140.15 | 57.84 |
| Recker | 543.04 | 333.70 | 2,271.9 | 61 | 17 | 226.54 | 87.00 |

Both final attempts reused the analysis, Rust generation and compiled Cargo artifacts. These peaks describe incremental retries. A clean build under the same limit remains unverified. The code section alone exceeds both packaged alternatives for each CLI. The raw PE section sizes in the JSON separate executable code, read-only data and unwind metadata. Further work should measure which generated functions contribute the most bytes and check whether partitioning or generic instantiation duplicates them before attributing the difference to any one cause.

## Compatibility

- Axios stops in `follow-redirects/index.js` at a function-local `var exports` binding. The test includes DOM declarations for Axios types in [web.json](inputs/web.json).
- Express stops in `express/lib/view.js` at a computed `require(mod)` in the template loader.
- The Lodash row imports the two named modules individually. The full package, Day.js 1.11.13 and semver 7.7.4 also failed separate native frontend probes and are outside the eight-row comparison.

[Diagnostic sites](blocking-sites.csv) groups 1,302 diagnostics across those five probes. The two planning failures match the initial build blockers. The other 1,300 entries come from isolated lowering with recovery. The counts can include cascades and may point to the same underlying compiler defect. Paths are relative to the benchmark inputs.

## Reproduction

Use Windows x64, the tool versions above, Node 24 with npm next to node.exe, Python 3 with the blake3 module for the CLI graph names, and a built js-rust compiler with the runtime Cargo dependencies available offline. Check out [Raffel at be474112](https://github.com/forattini-dev/raffel/tree/be474112e601aa676395f72f57075a87d2c7df13) and [Recker at 8501b560](https://github.com/forattini-dev/recker/tree/8501b56016d97dc1394e59d253519616a8d49534) with their respective dependencies installed, including tsx. The harness installs the remaining dependencies in an empty scratch directory from the included npm lock.

```powershell
node benchmarks/native-comparison/library-sizes/run.mjs $scratch $compiler $node26 $bun $raffel $recker
```

Append case names such as `ms axios express` to run a subset. The runner writes each build log, reference output, check result, diagnostic report and executable under `$scratch/artifacts`. Its summary in `artifacts/results.json` contains byte counts only for verified executables. The exit code is nonzero if a requested comparison fails, including the two known failures. Use a fresh scratch directory for each invocation. Paths, line endings and the exact dependency installations can affect byte counts. The recorded snapshot combined separate serialized passes using the same entries. The checked-in runner consolidates them for future runs.
