# Dogfooding: compiling real projects natively

js-rust's native driver (`packages/compiler-rust`, run with `--no-engine`) compiles TypeScript and JavaScript to a native binary with no JavaScript engine and no fallback. The best evidence that it works is compiling large, real programs that were never written with js-rust in mind. This document lists the projects we use as that yardstick, where each one stands, and how you can help move them forward.

## The goal

Build a native binary for each project below, and have it behave like the same program under Node 24: identical stdout, stderr and exit codes for the behaviors we exercise. If js-rust can compile these, it can compile most real-world TypeScript.

The rules for getting there:

- **Port behavior for real.** Each unsupported API or language shape is implemented natively, not worked around by name or path of the consuming project.
- **Refuse explicitly, never diverge silently.** A shape that is not ported yet fails with a compile-time `JSRN1001` diagnostic, or with an `JSR1031` error thrown when that code runs. A native binary must never quietly do something different from Node.
- **Every fix is pinned by a test.** A small differential fixture under `tests/corpus/rust-native-<family>/` runs under Node and as a native binary with byte-identical output, and is registered in `packages/compiler-rust/tests/native.rs`. Each `JSR1031` refusal gets a native-only test. When a case only reproduces inside one project's real type graph, a unit test in the affected module covers the rule.

## Target projects

All of them are public repositories.

| Project | Repository | Entry point | Status | Next step |
| --- | --- | --- | --- | --- |
| protobufjs | [protobufjs/protobuf.js](https://github.com/protobufjs/protobuf.js) | `index.js` | A standalone CommonJS consumer of 7.6.5 matched Node 24.15.0 on module initialization and utilities, schema parsing and lookup, and a binary round trip through Writer and Reader. | Message constructors generated from strings remain unsupported. |
| ESLint | [eslint/eslint](https://github.com/eslint/eslint) | `bin/eslint.js` | The installed JavaScript distribution at 9.39.5 passed the standalone frontend's type check without a project file. The full build stopped at `import(optionsURL)` in `lib/eslint/eslint-helpers.js`. Linked diagnostics reported issues in 149 of 524 units when probed individually. | Determine which configuration modules are known at build time. Keep an explicit diagnostic for unresolved requests. |
| raffel | [forattini-dev/raffel](https://github.com/forattini-dev/raffel) | `src/mcp/cli.ts` | At `be47411`, the strict Windows build with `--env-default LOG_FORMAT=json` compiled 54 packages with a peak of 2,901.1 MiB. All 37 MCP stdio replies matched Node, including 19 tool calls. | The development logger still needs a JavaScript worker. Native error output lacks the Node stack trace. See the checkpoint below. |
| red-skills-release | [reddb-io/redskilled](https://github.com/reddb-io/redskilled) | `apps/release/src/cli.ts` | Built a strict native executable at `dcc06b9`. Reading the original object after an `in` guard brought parity with Node from 23/32 to 32/32 local cases. | Run the [release checks](#release-cli-checks) after changing dynamic property reads. Keep network operations separate. |
| red-dev | [reddb-io/red-dev](https://github.com/reddb-io/red-dev) | `src/main.ts` | At `0b899f4` the strict CLI built after raising the generated crate's recursion limit. Help and version matched Bun 1.4.5 with both long and short flags. The source rejects Node. | Run the [red-dev checks](#red-dev-checks) in isolation. Provisioning remains untested. |
| redskilled | [reddb-io/red-skills](https://github.com/reddb-io/red-skills) | `apps/redskilled/src/cli.ts` | At `f25cca9` the strict native binary matches Node with tsx for `--help` and `--version`. | Test daemon operations in isolation. |
| brain | [reddb-io/red-skills](https://github.com/reddb-io/red-skills) | `apps/brain/src/cli.ts` | At `f25cca9` the CLI built in strict mode after lowering the SDK's asynchronous loop condition. The separate MCP entry passed strict IR validation after fixing 46 namespace calls. After the prototype and CommonJS array fixes, both `--help` and `--version` matched Node with exit code 0 and empty stderr. | Run the [CLI checks](#brain-rsp-and-redskilled-cli-checks) after changes to startup or module initialization. |
| rsp | [reddb-io/red-skills](https://github.com/reddb-io/red-skills) | `apps/rsp/src/cli.ts` | At `f25cca9` the Rust driver built the original CLI in strict mode. Both help and version matched Node byte for byte. | Exercise local subcommands with a disposable store. |
| redcode | [reddb-io/redcode](https://github.com/reddb-io/redcode) | `packages/util/src/effect-flock.ts`, then the CLI | Got past Effect's class mixins, the project's own standard library and several runtime builtins; the latest probe was interrupted for lack of memory. | Re-run the probe, then move on to the CLI. |
| recker | [forattini-dev/recker](https://github.com/forattini-dev/recker) | `src/cli/bootstrap.ts` | At `8501b56`, the original single-crate rustc process was stopped at a sampled 16,152 MiB. The strict Windows dev build linked 62 libraries and 15 bridge crates at a job peak of 3,731.7 MiB. Both `--help` and `version short` matched Node. | Exercise additional local commands in isolation. Avoid `--version` at this revision because it triggers a request. |

The detailed log of every fix, with the fixture that covers it, is in [`.red/code/plans/2026-11-21-dogfood-targets-handoff.md`](.red/code/plans/2026-11-21-dogfood-targets-handoff.md) (in Portuguese).

## Standalone JavaScript checks

Use the original installed protobufjs 7.6.5 entry and a separate scratch directory outside a TypeScript project. The harness writes a CommonJS consumer there, checks the build metadata and compares the native process against Node. Each native case runs with an empty `PATH`.

```sh
node scripts/run-resource-limited.mjs -- node tests/dogfood/protobufjs-native.mjs <compiler> <path-to-protobufjs/index.js> <scratch>
```

The binary round trip writes two fields as bytes `08 96 01 10 01` and reads back the tags and values. The schema case parses a proto3 declaration and looks up the field IDs and types. Neither case requests a generated message constructor.

Pass the installed `@grpc/proto-loader` 0.8.1 entry as an optional fourth argument to the protobufjs harness for a separate CommonJS startup comparison. This dependency loads descriptors and calls `Function(source)` in `@protobufjs/codegen` 2.0.5. The compiler collected 44 candidate constructor bodies from the IR. All 33 distinct message constructor strings observed in the reference process matched those candidates. Only exact matches select precompiled functions. The compiler runs neither the project nor the generator to collect candidates.

## Incremental translation on December 15, 2026

The r238 Windows x64 dev run verified the binary path after adding editable library export and per-module semantic checks. The three builds of each application produced identical SHA-256 values for the executable, IR and backend Rust. The seven behavioral checks passed, including 37 Raffel MCP responses with the JSON logger default. The first translation, full translation and cached translation each reused the same 222 Cargo packages. The peak across all 21 builds was 2,524.7 MiB in the first Recker translation. The compiler ran with a 4,096 MiB job limit and one Cargo worker.

| Application | Full translation (s) | Cached translation (s) | Peak with cache (MiB) | Fresh packages |
| --- | ---: | ---: | ---: | ---: |
| redskilled | 19.42 | 4.58 | 50.0 | 9 |
| red-skills-release | 30.07 | 5.90 | 65.1 | 12 |
| rsp | 68.29 | 13.20 | 85.8 | 14 |
| brain | 82.14 | 10.89 | 104.3 | 15 |
| red-dev | 219.21 | 15.25 | 217.4 | 40 |
| raffel | 1,303.98 | 24.69 | 342.2 | 54 |
| recker | 1,447.04 | 71.96 | 493.3 | 78 |
| **Total** | **3,170.15** | **146.47** | **493.3 max** | **222** |

The cache saved 3,023.68 seconds (95.38%) on unchanged inputs in r238. Workstation load varied across runs. Compare the two timings within each run. These seven measurements use warm Cargo packages and exclude the first translation. The seven application checks exercise native executables. The editable library exporter has separate coverage.

For the separate edit test, changing a single TypeScript leaf in a 41-file program checked the leaf and its importer and reused 39 modules' semantic results. The backend reused 40 function bodies and emitted one. The IR and Rust matched a cache-disabled build. The directory export test wrote 41 files on the initial translation, zero on a repeat and one after a leaf edit. A separate type-only re-export test verified that changing the exported type still produced a diagnostic in the unchanged transitive consumer.

### Previous run and reproduction

The r233 Windows x64 dev run rebuilt all seven unchanged application entries with Rust 1.98.0, a single Cargo worker and a 4,096 MiB Windows job limit per build. The entries ran sequentially. With Cargo warm in both measurements, enabling the translation cache reduced elapsed time from 1,149.17 to 63.28 seconds. That saved 1,085.89 seconds (94.49%) in this run. The peak across the seven cached rebuilds was 493.8 MiB.

| Application | Full translation (s) | Cached translation (s) | Peak with cache (MiB) | Fresh packages |
| --- | ---: | ---: | ---: | ---: |
| redskilled | 5.55 | 2.00 | 51.0 | 9 |
| red-skills-release | 13.68 | 2.73 | 66.0 | 12 |
| rsp | 20.94 | 4.51 | 85.5 | 14 |
| brain | 28.18 | 4.52 | 104.4 | 15 |
| red-dev | 89.77 | 9.49 | 217.6 | 40 |
| raffel | 439.86 | 15.68 | 343.0 | 54 |
| recker | 551.19 | 24.35 | 493.8 | 78 |
| **Total** | **1,149.17** | **63.28** | **493.8 max** | **222** |

Use Node 24.15.0 and run `node tests/dogfood/native-crates.mjs <compiler> <manifest.json> <output-dir> <bun-executable> --raffel-json --benchmark` with the original survey manifest and a shared `JS_RUST_NATIVE_CARGO_TARGET_DIR`. The harness runs each project three times using its own TypeScript configuration, `--no-engine` and `--crate-bytes 2300000`. It primes both caches, disables translation caching for a full check and emission, then enables it for the final rebuild. Each column includes the driver, limiter startup, Cargo, staging and publication. The timings exclude hashing by the harness and behavioral checks. See `native-crates.json` for per-build wall times, phase timings, memory and SHA-256 values, and `translation-benchmark.json` for totals.

All seven executable, Rust and IR triples matched byte for byte across the three builds. Both timed builds reused all 222 generated packages. Each cached build skipped frontend and emission work. The first pass after a compiler change released cached module namespaces and Buffer objects during program teardown. It rebuilt 35 packages and reused 187. Recker reached 3,733.2 MiB in that pass. The earlier r229 run built all 78 Recker packages from scratch and reached 3,737.0 MiB. The seven unchanged entries took 1,705.51 seconds with translation caching off and 89.27 seconds with caching on in r229, and 1,136.31 and 91.20 seconds respectively in r231. These are individual measurements under varying workstation load. The timings do not predict the cost of editing a dependency.

The separate `incremental::one_module_edit_preserves_independent_bodies` test changes one constant across 40 imported TypeScript modules. The r233 experiment rechecked the entry, reused 40 of 41 function bodies and rebuilt two of 44 packages in 1.62 seconds. The output changed from 1260 to 1334. The edited IR, Rust and executable matched a full translation by SHA-256. This synthetic case keeps function positions and signatures stable.

The harness checked 46 CLI cases and 37 Raffel protocol replies. Only Raffel used the opt-in `--env-default LOG_FORMAT=json` in all three runs. Its default pretty transport and the extended CLI sweep remain separate compatibility work. The compiler contains no project-name selection for caching or static expression lowering.

## Raffel checkpoint on December 15, 2026

The r227 Windows x64 dev build used the original Raffel 1.1.112 checkout at `be47411`, its installed dependencies, its own TypeScript project and Rust 1.98.0. It precompiled 44 constructor bodies and built 41 libraries, 12 bridges and the executable in 48m 54s, with zero generated packages reused. The Windows job peaked at 2,901.1 MiB out of 4,096 MiB. Build metadata recorded `engine=none`, `externalFfi=false` and `semanticDiagnosticsAccepted=false`.

The r228 rerun with the same target directory reused all 54 generated packages and peaked at 2,023.8 MiB. The IR, Rust source and executable had identical SHA-256 hashes across both runs. The build took 1,101 seconds, including 629 seconds in the frontend, 410 seconds emitting Rust and 25 seconds in the Cargo phase. That version cached only the generated packages. Help, version and all 37 protocol replies passed again. Explicitly setting `LOG_FORMAT=pretty` in development overrode the default and reproduced the unresolved `pino-pretty` transport error.

Reproduce with Node 24.15.0 as the reference. Set `JS_RUST_LIMIT_MEMORY=4G`, `CARGO_BUILD_JOBS=1` and `JS_RUST_TRACE_PHASES=1` for the build. Use the same Cargo target directory on subsequent runs.

```sh
node scripts/run-resource-limited.mjs -- <compiler> build <raffel-checkout>/src/mcp/cli.ts --project <raffel-checkout>/tsconfig.json --no-engine --crate-bytes 2300000 --env-default LOG_FORMAT=json --out <native-exe>
node scripts/run-resource-limited.mjs -- node tests/dogfood/raffel-stdio.mjs <raffel-checkout> <native-exe> --sweep --embedded-json
node scripts/run-resource-limited.mjs -- node tests/dogfood/recker-native.mjs <raffel-checkout> <native-exe> --raffel --sweep
```

The probes run the executable with empty `PATH` and no `LOG_FORMAT` in its environment. The stdio reference uses Raffel's JSON logger. The probe compares complete parsed replies, checks IDs and protocol errors, and requires a clean exit with empty stderr. The 37 replies cover six discovery requests, 19 tool calls, seven resource reads, four prompt requests and one unknown method. The initialized notification expects no reply. A matching error response counts as a protocol match. The original files were available for reads, including `package.json` for the version.

An expression-bodied async wrapper now adopts either arm of `T | Promise<T>` before projecting the result. This fixes the null request ID seen on the first tool invocation. The opt-in default selects Raffel's existing JSON logger. A build without that option still takes the unsupported `pino-pretty` worker path in a clean development environment. The seven-entry harness retains that baseline.

The CLI sweep matched stdout, stderr and exit status byte for byte on 32 of 33 commands. `new`, `new --help` and `explain --help` now accept the missing positional arguments correctly. Bare `explain` exits with status 1 and the same error message, but Node also writes stack frames. The sweep reports that difference and exits nonzero.

For a targeted run with the seven-entry harness, use `node tests/dogfood/native-crates.mjs <compiler> <manifest.json> <output-dir> <bun-executable> --raffel-json raffel`. This records the embedded default in the build report and checks help, version and the 37 stdio replies. Omit the final target name to include all seven programs. The 33-command CLI sweep remains a separate check.

### Earlier measurement on December 14

Run the original installed `src/mcp/cli.ts` with its `tsconfig.json`, Rust 1.98.0 and the 2,300,000-byte crate budget described below. The r225 Windows x64 dev build took 1,668 seconds. It built 41 libraries, 12 bridges and one executable, with zero generated packages reused. The Windows job included the compiler, Cargo, rustc and linker. Its peak was 2,889.4 MiB under the 4,096 MiB limit. Build metadata recorded `engine=none`, `externalFfi=false` and `semanticDiagnosticsAccepted=false`.

The regular seven-entry harness still reports a failure for Raffel. Its clean environment triggers the default development transport, which needs package resolution and a JavaScript worker. For the separate no-engine check, use Raffel's supported `LOG_FORMAT=json` setting. The following probes set it for both sides and remove `PATH` from the native process. Node 24 is the reference process.

```sh
node scripts/run-resource-limited.mjs -- node tests/dogfood/recker-native.mjs <raffel-checkout> <native-exe> --raffel --json-log
node scripts/run-resource-limited.mjs -- node tests/dogfood/raffel-stdio.mjs <raffel-checkout> <native-exe>
```

Help matched all 4,793 stdout bytes and version printed `raffel-mcp version 1.1.112`. The stdio probe matched initialization, ping and the complete lists of tools (25), prompts (15), resources (50) and resource templates (6). Both processes exited successfully. The original checkout was available for file reads, including the version in `package.json`. Portability without those files remains unverified.

At r225, `raffel_getting_started` returned a null ID. The earlier r224 JSON logger sweep matched 29 of 33 CLI cases. The standalone `ws` consumer also enumerated three additional constructor properties. These checks are separate from the historical seven-entry result below.

## Original entry survey

Reproduce the 35-entry manifest from five local checkouts with dependencies installed. The release app comes from `redskilled`. The redskilled, brain and rsp CLIs come from `red-skills`. Use the revisions in the table. For red-dev the December 11 run used `0b899f4`.

```bash
node tests/dogfood/original-survey.mjs <recker> <raffel> <redskilled> <red-skills> <red-dev> > <scratch>/originals.json
js-rust survey <scratch>/originals.json --jobs 2 --timeout-seconds 3600 --out <scratch>/report.json
```

The survey checks IR for seven application entries and 28 modules. To verify native output, build the seven `application-entry` inputs separately with `--no-engine` and their own `--project` paths. Keep strict results separate from probes that accept semantic diagnostics.

Compare two complete sets of `diagnose` reports from the same source revisions and paths. Include every shard of each run, separated by `--` between the two runs. The comparison rejects incomplete or overlapping ranges and mismatched units or analysis settings. It groups repeated diagnostics at one source range and lists newly reported, remaining and disappeared locations. One failed declaration can cause several downstream diagnostics. Verify any apparent fix in a full build.

```bash
node tests/dogfood/compare-diagnostics.mjs old-recker.json old-raffel.json -- new-recker.json new-raffel.json > changes.json
node tests/dogfood/compare-diagnostics.mjs --markdown old-recker.json old-raffel.json -- new-recker.json new-raffel.json > checklist.md
node tests/dogfood/compare-diagnostics.mjs --markdown --source-root <checkouts-directory> old-recker.json old-raffel.json -- new-recker.json new-raffel.json > locations.md
```

Use `--source-root` with the same checkouts that produced the reports. The checklist adds line numbers for local files inside that directory. Missing sources and files outside it keep their recorded paths and byte ranges.

## Windows checkpoint for the December 13 run

The local v126 driver produced Rust for all five previously working CLIs with `--no-engine`, no external FFI and no accepted semantic diagnostics. Rust 1.98.0 linked the executables for Windows x86-64. The three CLI harnesses below reproduced 38 matches with Node 24.15.0 and four with Bun 1.4.5, including the expected nonzero exits. This covers the offline cases listed below. The v132 driver emitted fresh Rust for those same five inputs and all five passed `rustc --emit=metadata`. The v142 driver repeated all five metadata checks. The v145 driver emitted fresh Rust for all five targets. The v145 executables matched all 42 CLI comparisons, including the four Red-dev cases against Bun.

The v132 Recker run was stopped with 30.4 GiB of private memory during emission. A small reproduction with 12 consecutive synchronous conditionals in an async function emitted the common tail 4,096 times. The v134 planner emits it once and keeps branches with control transfers or suspension points separate. The v134 run reached the full list of unsupported suspension shapes. The local v134 differential run matched Node on 68 distinct programs.

The v147 Recker run emitted 122,083,059 bytes of Rust in 841 seconds. Checking the generated file with Rust 1.98.0 and the SQLite runtime reported five errors. Three involved an async switch, one involved assignment to a class capture and one required an explicit dynamic receiver type. The v156 driver includes changes for those cases and emitted the full crate in 844 seconds. The memory sample in the project table covers the driver and excludes rustc.

After linking, run `node tests/dogfood/recker-native.mjs <recker-checkout> <binary>`. This harness compares the local `--help` and `version short` commands. Avoid `--version` because Recker interprets it as an HTTP request.

TypeScript 6.0.3 in the original Raffel checkout passed `node node_modules/typescript/bin/tsc --project tsconfig.json --noEmit`. A separate check with the CLI as the only executable root also passed. Loading every installed ambient package introduced the DOM declarations and reproduced TS2322 in `src/http/app.ts`. The pinned frontend also reported TS7031 for the default parameter of a contextually typed object method in `src/server/planner.ts`. The v162 strict build passed both checks without `--allow-semantic-errors` and then stopped at the EventEmitter base class in gRPC.

A separate set of 36 local programs used the Node declarations from Raffel. With identical TypeScript inputs, the number matching Node 24.15.0 on exit status, stdout and stderr rose from 19 at v133 to 31 at v137, 34 at v139 and 36 at v142. Five v147 checks covered loopback GET and POST, Request bodies, URL-encoded data and invalid URL rejection. Request and Response copies cover buffered bodies. Cloning a live stream still needs a tee.

The diagnostic runs used the same nine files, 73 units and declaration catalogs. Distinct source ranges fell from 147 at v104 to 105 at v129, 100 at v142, 96 at v147 and 83 at v157. The last comparison removed 13 locations in Raffel and added none. Recker accounts for 39 current ranges and Raffel for 44. Check the 23 locations with specific diagnostics first. The other 60 report only an unlowered binding and may include cascading errors. These counts describe isolated lowering with statement recovery. A successful full build can resolve bindings that are absent during isolated analysis.

## Windows checkpoint for the December 11 run

The starting compiler commit was 8ee4666f8a. Five original applications built with the Rust driver in strict mode. The release CLI matched Node 24.15.0 in 32 offline cases. Brain, RSP and redskilled each matched help and version, bringing the Node total to 38 matches in 38 cases. Red-dev matched Bun 1.4.5 in four separate cases. Recker and Raffel still require full builds.

All 28 separate module entries produced validated IR. Of those, 24 passed strict checks and four Raffel modules allowed semantic diagnostics. The last module to pass was the brain MCP server. The results span several local compiler revisions. Repeat the survey and the application builds on one revision before a release.

To collect all namespace receiver failures for one entry, set `JS_RUST_TRACE_PHASES=1` and run its normal build. Count distinct file and source ranges from the `receiver diagnostic` lines. The CLI and MCP server shared four calls in Zod v4. The server also used eight Zod v3 exports at 42 sites. The tests in `rust-native-namespace-factory` and `rust-native-namespace-static-copy` cover the positive cases. The Rust integration test `receiver_boundaries_preserve_previous_native_artifacts` checks that possible changes to the copied function still block compilation and preserve prior outputs.

The AJV startup failure can be reproduced separately with a TypeScript entry that imports `"ajv/dist/vocabularies/draft7.js"` for its side effects and then prints `"ready"`. Use AJV 8.20.0 and Node 24.15.0. Before the fix, setting `JS_RUST_TRACE_TYPES=1` and `JS_RUST_TRACE_THROW=1` identified a failed array check for `format_1.default`. The native smoke test now prints `ready` and exits successfully. The self-contained `rust-native-commonjs-array-registry` fixture also verifies identity and mutation through the imported arrays. This test covers initialization only.

## Recker checks

Use the original checkout at `8501b56` with its installed tsx, Node 24 and the executable built from `src/cli/bootstrap.ts`. The Rust driver selects the SQLite runtime for this source. Preserve the same feature when checking or linking the emitted file manually.

```sh
node tests/dogfood/recker-native.mjs <recker-checkout> <native-executable>
```

The checks compare `--help` and `version short` byte for byte with Node, including stderr and the exit status. The reference version must match the checkout's package metadata. Keep `--version` out of this suite because this revision interprets it as a hostname and attempts a GET.

## Red-dev checks

Use the original checkout at `0b899f4`, Node 24.15.0 and Bun 1.4.5. Compare the native executable with Bun for `--help`, `--version`, `-h` and `-V`. The test also verifies that the original source explicitly requests Bun when run under Node. Each invocation gets its own temporary directory for cached and bundled files.

```bash
node tests/dogfood/red-dev-native.mjs <red-dev-checkout> <native-executable> <bun-executable>
```

## Brain, RSP and redskilled CLI checks

Use Node 24.15.0 and the locked dependencies in the red-skills checkout. Build each original CLI with its application tsconfig and --no-engine. From the js-rust repository root, run the following commands.

```bash
node tests/dogfood/red-skills-cli-native.mjs <red-skills-checkout> brain <brain-executable>
node tests/dogfood/red-skills-cli-native.mjs <red-skills-checkout> rsp <rsp-executable>
node tests/dogfood/red-skills-cli-native.mjs <red-skills-checkout> redskilled <redskilled-executable>
```

These six offline checks compare stdout, stderr and exit status for --help and --version. Brain runs directly with tsx. The RSP and redskilled launchers use the URL pathname for argv[1] so their original entry guards run on Windows. The checks stop before the interactive UI and daemon operations.

## Release CLI checks

Use Node 24.15.0 and a checkout of `reddb-io/redskilled` at `dcc06b9` with its locked dependencies installed. Build `apps/release/src/cli.ts` with the Rust driver, `--project apps/release/tsconfig.json` and `--no-engine`. Run from the js-rust repository root.

```bash
node tests/dogfood/release-cli-native.mjs <redskilled-checkout> <native-executable>
```

The test compares stdout, stderr and exit status in 32 offline cases. It supplies the URL pathname as Node's `argv[1]` so the original CLI's entry guard also runs on Windows. Add `--quick` for six cases. The test excludes `run` and `watch`, which talk to GitHub.

## How to help

1. **Build the native driver** with `pnpm build:compiler-rust`, which selects the pinned Rust toolchain. On a machine with little memory, build it directly with one job instead:

   ```bash
   cargo build -j 1 --manifest-path packages/compiler-rust/Cargo.toml --bin js-rust
   ```

2. **Clone a target project, install its dependencies, and probe it.** Lowering to IR is enough to find the next blocker, and much cheaper than a full native build:

   ```bash
   cd <project>
   <js-rust>/packages/compiler-rust/target/debug/js-rust build <entry> \
     --project tsconfig.json --allow-semantic-errors --no-engine \
     --emit ir --out <scratch>/probe.ir.json
   ```

   `--allow-semantic-errors` is there because the type checker js-rust embeds still reports a few false errors on code that `tsc` accepts. The first `JSRN1001` line tells you what is not ported yet.

3. **Reduce the blocker.** Large probes are slow. A small file inside the project that imports only the real modules or types involved usually reproduces the same failure in seconds.

4. **Write the fixture, then the fix.** Add `tests/corpus/rust-native-<family>/main.ts` (or `.cjs`/`.mjs`) that reproduces the behavior, check it against Node with `packages/compiler-rust/tools/native-parity.sh <fixture>`, implement the behavior in `packages/compiler-rust` and `packages/runtime-rust`, and register the fixture in `packages/compiler-rust/tests/native.rs`.

5. **Re-run the probe** to find the next blocker, and update the table above when a project reaches a new milestone.

### Diagnostics

| Variable | What it shows |
| --- | --- |
| `JS_RUST_TRACE_PHASES=1` | Time spent in each compiler phase and in each round of value-layout planning. |
| `JS_RUST_TRACE_VIEWS=1` | Record view pairs the compiler could not prove compatible. |
| `JS_RUST_TRACE_UNIONS=1` | Union arms and recursive layouts with no native representation. |
| `JS_RUST_TRACE_TYPES=1` | In a built binary, which runtime type check failed and where. |
| `JS_RUST_TRACE_THROW=1` | In a built binary, a backtrace for each native `TypeError`. |

### Resource needs

Run one build at a time through the repository limiter. On Windows it requires Python 3 on PATH and puts the command and its descendants in one Windows Job Object, including Cargo, rustc and the linker. The default committed memory limit is 3 GiB per invocation. The wrapper reports the peak on stderr. A denied allocation can appear in the reported peak. The budget excludes unrelated processes and the outer launcher. The Windows wrapper uses noninteractive stdin and does not apply the Linux CPU, I/O or swap settings. Calling the compiler directly bypasses the wrapper.

```powershell
$env:JS_RUST_LIMIT_MEMORY = "4G"
node scripts/run-resource-limited.mjs -- cargo build --offline --manifest-path packages/compiler-rust/Cargo.toml --jobs 1
node --test tests/dogfood/windows-build-job.test.mjs
```

Use `--emit chunks` to inspect module groups and static import cycles even if lowering is blocked. Use `--emit chunk-abi` after lowering succeeds to see cross-group references and the generated size of shared code. Setting `JS_RUST_NATIVE_RUST_MODULES=1` writes multiple Rust source modules within one crate. Rustc still processes the whole crate together.

### Native crate builds and reuse

Use a positive `--crate-bytes` budget to build the generated program as separate Cargo packages. The default build stays on the single-crate path. The example uses the Windows memory limiter, an already built native compiler, and a stable Cargo target directory. Use a separate output path for each program. Run one target at a time.

```powershell
$env:JS_RUST_LIMIT_MEMORY = "4G"
$env:JS_RUST_TRACE_PHASES = "1"
$env:JS_RUST_NATIVE_CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA "js-rust/native-programs"
node scripts/run-resource-limited.mjs -- $compiler build $entry --project $project --no-engine --crate-bytes 2300000 --out $binary
```

For the complete seven-entry check, use Node 24 and the manifest generated by `tests/dogfood/original-survey.mjs`. Run `node tests/dogfood/native-crates.mjs <compiler> <manifest.json> <output-dir> <bun-executable>`. Append target names to select a subset. The runner limits each build and comparison independently, saves their logs, and writes `native-crates.json` after each target. On Windows the build result includes the job peak. On other platforms the runner reports a null peak. Build failures skip execution of any old binary and the runner proceeds to the next entry.

On December 14, 2026, one Windows x64 run with Rust 1.98.0 and the example budget built all seven entries and recompiled all 221 generated packages. Dependencies could be cached. Recker had the highest peak at 3,731.7 MiB. Of 46 checks against Node 24.15.0 or Bun 1.4.5, 44 matched. Both failures were Raffel startup checks. The runner returns a nonzero status if any check fails. Inspect `build.code` and `compare.code` separately.

To measure reuse, repeat the command in the same shell with a different output directory. Keep the input paths, Cargo directories, toolchain, flags and build script environment stable. Compare `build.built`, `build.fresh` and the executable hashes. When an unchanged app recompiles, inspect the first dependency in its build log. Set `CARGO_LOG=cargo::core::compiler::fingerprint=info` before running to trace invalidations.

The translator runs in a separate process and stages the validated IR, Rust source and ownership map. It exits before the parent partitions Rust or launches Cargo. Cargo runs offline with one job. The shared crate owns runtime types, state and generic helpers. Function bodies and their private async frames stay together. The binary installs typed links between libraries, including cyclic calls, before starting the program. Large graphs split this setup into bridge crates of up to 96 tables with 48 imports each. Each bridge depends only on the libraries it connects. The byte budget applies to function groups before imports are added. A shared crate, a single large function and the final linker can each exceed that budget. Use the limiter for an enforced memory ceiling.

The compiler stores a per-entry graph under `graphs-v1` in the native target directory. It writes unchanged files only once and keys generated libraries by source and manifest. Look for the trace line with the graph path and its `last-build.json` with built and fresh package names. Repeating a build still validates, lowers and emits the input. Cargo reuses whole packages, with rustc incremental mode disabled. Edits to shared types, the toolchain or partition boundaries can invalidate several libraries. Old graph versions occupy disk until removed. Never remove graphs while a build is active.

Run `node tests/dogfood/module-sharing.mjs <diagnose-report.json>` to reuse a saved source graph. The report follows static imports from startup and each dynamic target. It groups modules reached by the same set of targets, so each source contributes bytes exactly once. The groups describe candidates for reuse. The byte counts measure original JS and TS and cannot predict the memory needed by rustc. Keep startup effects, lazy evaluation and static cycles intact when choosing crate boundaries.

## Open questions for the maintainer

- CommonJS dependencies larger than 4 MB that no executed code needs (raffel reaches the whole TypeScript compiler through a lazy import) are not compiled; importing or requiring them throws `JSR1031`. The limit can be changed with `JS_RUST_LAZY_COMMONJS_SOURCE_LIMIT`.
- `fs.watch`, `fs.watchFile` and `fs.unwatchFile` throw `JSR1031` when called instead of being ported.
