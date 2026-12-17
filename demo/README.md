# One orders application, three standalone programs

This is an independent npm application with its own [manifest](package.json) and lockfile. It imports 30 runtime dependencies from plain ESM and CommonJS. It has no TypeScript configuration, compiler profile or package-specific replacement. Use it to expose interactions between packages. When a failure appears, reduce it to a language or platform behavior, add a dependency-free regression against Node, and fix that behavior in the compiler or runtime. Never select an implementation by package name, path, version, or expected receipt.

## What runs

[The entry point](index.mjs) adds a random 12-character nanoid to a fixture order and signs and verifies the claims with jose. [The order module](order.cjs) sends the decoded ID through an Axios interceptor and an in-memory adapter to an Express 5 parameterized route. The adapter uses qs and cookie with a locale parsed from a string by dotenv. The route reads a YAML document, adds a fee with Lodash, crosses leap day with date-fns and Day.js, escapes a query value with escape-html, and uses ms and mime-types. A protobufjs writer and reader round-trip two unsigned integers. fast-deep-equal compares the result and bytes formats the wire length. Axios decodes the JSON response before the program prints the receipt and the length of the verified identifier.

The receipt also contains the path from parseurl, an encodeurl filename, a pattern escaped by escape-string-regexp, content-type parameters, the media-typer subtype, the type-is match, the Vary header from vary, the last byte from range-parser, a fresh ETag check, the is-number result, the statuses label formatted by kleur, and the debug logger namespace. The runner checks imports against all 30 direct package names and verifies the computed values. Several direct dependencies are also transitive dependencies of other packages.

The transport calls Express directly so there is no port, network service, credential or wall-clock dependency. This exercises routing and promises. It does not measure HTTP sockets, TLS, concurrent load, every API in the packages or general JavaScript compatibility. The public signing key is fixture data only.

## Reproduce on Windows x64

Install the compiler and Rust dependencies described in the [native compiler guide](../packages/compiler-rust/README.md). The runner needs Python for the repository's Windows Job Object helper and three executable paths. The Node used to launch npm is also the source oracle. The separate Node binary must support `--build-sea`. From this directory run the following in PowerShell, substituting your executable paths.

```powershell
npm ci --include=dev --ignore-scripts --no-audit --no-fund
node index.mjs 123
npm run compare -- C:\tools\js-rust.exe C:\tools\node26\node.exe C:\tools\bun.exe
```

An optional fourth argument selects a fresh output directory. To repeat just the checks and process timings, run `npm run compare -- --rerun C:\path\to\the\output`. This checks the source hashes, lockfile, platform, expected receipts and all three executable hashes against the original report and writes a separate `rerun-<timestamp>.json`. The default is `artifacts/<timestamp>`. The runner leaves the executables, logs, esbuild metadata and a machine-readable report there. It fails on a missing measurement, failed command, unexpected exit status, stderr, changed rebuild digest or byte difference. Only the report from a complete run should be used for comparison.

```text
200 123|pt-BR|&lt;red db&gt;|131|2024-02-29|3600000|application/json|3B|true|/orders/123|receipt%20123.json|receipt\.json|utf-8|json|json|Accept, Cookie|2|true|true|OK|orders 12
```

Use the output directory from a completed comparison to measure warm execution. The optional `--before` directory supplies a second js-rust executable built with a different compiler from exactly the same application and lockfile. On a shared host, `--start-below 16` waits up to 120 seconds for a two-second system CPU sample at or below 16% before starting the series. The runner records system CPU usage over each full round in `roundBusyPercent` and over the entire comparison in `hostBusyPercent`. Every round is kept even if the machine gets busy later.

```powershell
node index.mjs --batch 500
python -B compare_batch.py C:\path\to\current --before C:\path\to\previous --orders 500 --rounds 5
```

[The batch runner](compare_batch.py) checks the source, lockfile and executable hashes. It starts a fresh process per round, rotates the order of executables and checks every receipt against the source and an independent formula. Each process first runs 20 complete warmup orders. Then it times 500 sequential orders with distinct IDs, including token creation, verification, dispatch and receipt accumulation. It prints receipts after stopping the clock. The phase timers cover authentication and the adapter plus route, with a small remainder for the loop and recording results. The table reports the median of the per-round means. Throughput is sequential and in memory.

CPU time and peak working set cover each entire process, including startup, warmup, printing and shutdown. CPU percentage divides total process CPU time by total process wall time, with 100% representing one logical processor. This avoids estimating short intervals from a buffered output pipe.

## What is measured

- Node SEA and Bun compile the same CommonJS bundle produced by esbuild from the entry point. Charge each the bundle time and take the higher peak across its two sequential steps. js-rust consumes the original JavaScript files directly with `build index.mjs --no-engine --compact`. The runner rejects an embedded engine, external FFI, binary packing, a project file or ignored semantic diagnostics.
- Each build runs serially in a Windows Job Object with a 3,800 MiB commit limit (3,984,588,800 bytes) for the command and its descendants. Cargo uses one worker. Peak committed memory differs from resident memory. Timings include the launcher, exclude dependency installation and compiler construction, and reflect the local caches. The runner repeats the Rust command unchanged and checks the binary SHA-256.
- The runner checks the source output against an independent receipt formula, then checks all three executable copies in temporary directories outside the project with an empty working directory and search path. Eleven inputs per executable give 33 comparisons. The default and explicit IDs 0, 7, 42, 119, 120, 123, 1000, 16375, 16376 and 65535 cover both sides of two Protobuf varint boundaries after adding 8.
- Fifteen additional runs per executable use order 123, rotate the order of the three programs and verify each result. Wall time spans process creation through exit, including initialization and one order with warm filesystem caches. These samples measure CLI latency. Server throughput requires a separate test. Sizes count the executable alone in decimal MB.
- Nine further process launches per executable pass `--ready` to stop just after imports, configuration, adapter creation and route registration. These samples include process creation, printing the marker and exiting. They exclude signing, verification and dispatch. They measure warm filesystem startup, with a new process each time.
- [The Windows sampler](measure.py) reads user and kernel CPU time and memory counters from the completed child process handle. CPU ms is their sum per launch. The CPU percentage divides total CPU time by total wall time across the 15 orders, where 100% represents one logical CPU. The reported RAM peak is the largest process working set across those launches. The JSON also gives peak committed bytes. Host busy percentage is a separate machine-wide counter.

## Binary size and repeated orders on Windows x64, 2026-12-17

[The section report](results-size.json) covers four builds of the same application, lockfile and 30 direct dependencies. [The final build](results-size-build.json) passed all 33 standalone comparisons. Its executable is 30.6% smaller than the large route checkpoint and 14.0% smaller than the version preceding that checkpoint. Node SEA measured 102.10 MB and Bun measured 117.59 MB. The table counts raw file bytes in decimal MB, including section padding. The total also includes headers and smaller sections.

| js-rust build | Total MB | Machine code (.text) | Read-only data (.rdata) | Function tables (.pdata) | Generated Rust MB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Before route changes, `e3729cfbcb` | 64.95 | 41.96 | 19.10 | 3.60 | 17.74 |
| Route checkpoint, `0cc70e1135` | 80.57 | 51.77 | 23.73 | 4.70 | 17.71 |
| Shared literal construction and size-aware support crates | 59.15 | 36.62 | 18.96 | 3.22 | 15.36 |
| Plus shared property reads and fewer copies | 55.88 | 34.26 | 18.22 | 3.04 | 15.23 |

The route changes increased the executable by 15.62 MB even though the generated Rust shrank slightly. The shared support crates had moved from `opt-level="z"` to `2` and the partitioner isolated dense initializers. That let LLVM optimize and inline more code. The increase includes 9.80 MB of instructions, 4.63 MB in read-only data and 1.09 MB in function tables. A diagnostic relink of the large checkpoint with `/MAP` placed 16.24 MB of Windows unwind data (`.xdata`) inside its 23.73 MB read-only section. That figure describes the entire section contribution at that checkpoint. The comparison cannot attribute each extra byte to a particular compiler flag.

The first reduction uses `opt-level="s"` and 16 code generation units for shared support crates in compact builds. The compiler also stored 15 large, pure array or object literals as data with interned strings and exact number bits. A shared constructor creates fresh values in property order. Expressions with observable evaluation, duplicate keys and prototype syntax keep their normal lowering. This removed thousands of construction and cleanup paths and reduced the generated library count from 12 to 9. The second reduction shares fixed-key property reads, handles intrinsic length reads directly and moves owned arguments and receivers through dynamic calls. Typed conversions retain their checks. These changes apply by expression and type across packages.

[Node's MSVC settings](https://github.com/nodejs/node/blob/main/common.gypi#L359-L367) enable function-level linking and aggressive inlining. [Bun's build configuration](https://github.com/oven-sh/bun/blob/main/scripts/build/config.ts#L1100-L1115) distinguishes size-focused builds and defaults to ThinLTO for releases without assertions or ASAN. [V8](https://github.com/nodejs/node/blob/main/deps/v8/src/ic/accessor-assembler.cc#L71-L98) and [JavaScriptCore](https://github.com/WebKit/WebKit/blob/main/Source/JavaScriptCore/jit/JITInlineCacheGenerator.cpp#L152-L170) check the object's layout before reusing a property access path. Here we kept LTO off under the build memory budget and used guarded intrinsic reads and a shared lookup path. These changes preserve calls to user functions and read current property values.

The final build used one Cargo worker and peaked at 1,431.4 MiB committed under the 3,800 MiB job cap. Cargo built 11 crates and reused one. The unchanged repeat hit both translation caches, reused all 12 crates and produced the same SHA-256 with a peak of 83.8 MiB. The launch series recorded 100% host CPU usage. Its timings are unsuitable for conclusions about startup. The [section reader](compare_size.py) verifies each executable against its own build report and rejects mismatched inputs. Supply completed comparison directories in chronological order.

```powershell
python -B compare_size.py C:\path\to\before C:\path\to\after
```

### Warm execution under contention

[The first run](results-size-busy.json) verified 10,000 receipts across four executables over five rounds of 500 orders after 20 warmups. System CPU usage averaged 98.59%. The table reports medians from that series and maximum working sets.

| Program | ms/order | Auth ms | Route ms | Orders/s | CPU ms/process | CPU share | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Node SEA 26.14.0 | 1.666 | 1.322 | 0.342 | 600 | 593.75 | 17.8% | 79.00 |
| Bun 1.4.5 | 1.706 | 1.313 | 0.362 | 586 | 562.50 | 6.8% | 73.02 |
| Route checkpoint | 10.846 | 2.441 | 8.353 | 92 | 4,843.75 | 58.0% | 40.86 |
| Compact revision | 10.654 | 2.207 | 8.416 | 94 | 4,812.50 | 73.4% | 33.38 |

The compact revision used 33.38 MiB of peak working memory against 40.86 MiB for the route checkpoint. The median route took 8.416 ms against 8.353 ms previously. The small difference in overall time is within the observed variation. Attempts to start below 25% and 55% system CPU usage timed out. A [second complete run](results-size-repeat.json) verified another 10,000 receipts at 99.98% host usage. The compact revision ranged from 10.688 to 32.068 ms per order across those five rounds. Neither run establishes a speedup or a reliable comparison with Node or Bun. Repeat on an idle machine before drawing a performance conclusion.

## Archived route execution with 30 dependencies on Windows x64, 2026-12-17

The [quietest complete series](results-route.json) compares the same 30-dependency program with the previous js-rust executable from [the earlier batch](results-batch.json) at revision `e3729cfbcb`. The previous executable's SHA-256 matches across both reports. The two js-rust binaries used compact mode without a JavaScript engine. CPU usage across the host averaged 16.48% and ranged from 13.83% to 19.02% per round. The older measurement at 99.04% host usage is unsuitable as the denominator for this change.

| Program | ms/order | Auth ms | Route ms | Orders/s | CPU ms/process | CPU share | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Node SEA 26.14.0 | 0.279 | 0.165 | 0.112 | 3,588 | 156.25 | 36.8% | 73.79 |
| Bun 1.4.5 | 0.241 | 0.122 | 0.119 | 4,155 | 78.13 | 19.1% | 69.89 |
| js-rust previous | 7.753 | 1.601 | 6.134 | 129 | 3,609.38 | 79.0% | 40.84 |
| js-rust current | 5.348 | 1.319 | 4.014 | 187 | 2,375.00 | 79.6% | 40.93 |

Five rounds of 500 orders after 20 warmups produced 2,500 verified receipts per program. The median order time fell by 31.0%, the route by 34.6% and process CPU time by 34.2%. The route still accounts for about 75% of the total. The current program takes 19.2 times as long as Node SEA and 22.2 times as long as Bun per order. These times cover sequential, in-memory requests. Each column uses its own median. The CPU and memory columns cover the whole process.

[Another series](results-route-final-repeat.json) averaged 26.17% host usage and measured 8.593 to 5.725 ms per order. A [confirmation run](results-route-confirmation.json) averaged 26.37% and measured 8.246 to 5.526 ms. The same input, warmup, count and executable hashes were used for all three comparisons. Use the following command to request the starting conditions for the quietest series.

```powershell
python -B compare_batch.py C:\path\to\current --before C:\path\to\previous --orders 500 --rounds 5 --start-below 16
```

### What changed

- [Separate diagnostic runs](results-route-diagnostics.json) timed sections of the generated Rust using local instrumentation. The previous program spent 651 of 1,399 route milliseconds between starting the order and reaching the first interceptor. Entering the handler after adapter dispatch took 92 ms. This includes runtime work and scheduling within each interval. The timing labels identify boundaries in this application. They do not assign all costs in an interval to a package.
- The runtime caches up to 64 compiled regex programs per thread for sources up to 1,024 UTF-8 bytes. It verifies both pattern and canonical flags and creates a fresh object with independent `lastIndex` for each evaluation. [V8 in Node](https://github.com/nodejs/node/blob/main/deps/v8/src/regexp/regexp.cc#L396-L410) and [JavaScriptCore](https://github.com/WebKit/WebKit/blob/main/Source/JavaScriptCore/runtime/RegExpCache.cpp#L41-L51) provided examples of pattern and flag matching. [Bun's node:util implementation](https://github.com/oven-sh/bun/blob/main/src/js/node/util.ts#L339-L357) provides an example of bounding a reusable cache.
- A 1,024-slot per-thread literal table reuses immutable string data and UTF-16 hashes. The compiler defers ordinary function prototype creation until a read, construction or descriptor query. The function's property store preserves identity and reassignment. Typed record reads check the declared slot and key before falling back to normal lookup. Compact builds isolate oversized initializers and enable more inlining in the shared support crates.
- The intermediate [build](results-route-build.json) measured 9.491 to 6.262 ms per order at [59.99% host usage](results-route-busy.json) and 11.102 to 7.897 ms at [41.43%](results-route-repeat.json). Instrumentation of that version recorded 448,534 dynamic reads taking 1,170 ms including nested operations, and 250,242 typed target copies taking 40 ms. Those counters include warmup. Nested timers overlap and cannot be added. The production binaries contain no such counters.
- The last change moves compiled function calls, common object reads and array and string length reads out of the large builtin dispatchers. It retains receiver, accessor, socket and emitter behavior. No function results or mutable object values are cached. [A direct comparison with the intermediate version](results-route-dispatch.json) measured 5.890 to 5.200 ms per order. The host rose from 11.58% to 68.37% across rounds, so this estimate is sensitive to scheduling.

### Build and launch

The [final build report](results-route-final-build.json) covers 33 matching outputs, 45 single-order processes and 27 startup probes. The js-rust executable grew from 64,950,272 to 80,571,392 bytes. Node SEA used 102,104,392 bytes and Bun used 117,593,600. The separate launch series averaged 45.6% host CPU usage. Median js-rust startup was 222.55 ms and launch through one order and exit took 232.42 ms. The warm timings above are measured inside the process.

Both js-rust builds used one Cargo worker and a 3,800 MiB Windows job cap. The first optimized version peaked at 1,849.6 MiB. The final compiler change missed the analysis and Rust caches and emitted 3,614 function bodies. Only one of 12 generated library sources changed, but Cargo rebuilt all 15 crates after the shared runtime had also been rebuilt during testing. That build took 2,753.13 s under heavy contention and peaked at 1,848.4 MiB. The unchanged repeat took 15.15 s, hit both translation caches, reused all 15 crates and reproduced the binary hash with a 93.0 MiB peak. These are measurements of the local cache state and workload.

## Archived repeated orders with 30 dependencies on Windows x64, 2026-12-17

[The final batch samples](results-batch.json) compare two compiler builds against Node SEA and Bun on the same application. The baseline compiler predates the runtime and code generation changes below. Both js-rust programs include the batch harness, use compact mode and run without a JS engine. Each of the four programs produced 2,500 verified receipts over five rounds. The Node source oracle produced the same 500 receipts as the independent formula.

| Program | ms/order | Auth ms | Route ms | Orders/s | CPU ms/process | CPU share | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Node SEA | 2.081 | 1.757 | 0.316 | 480.6 | 578.1 | 15.4% | 76.08 |
| Bun | 1.573 | 1.214 | 0.358 | 635.9 | 546.9 | 21.5% | 69.43 |
| js-rust before | 97.443 | 26.212 | 71.164 | 10.3 | 32562.5 | 64.3% | 40.00 |
| js-rust current | 19.728 | 3.617 | 15.939 | 50.7 | 6750.0 | 64.0% | 40.75 |

The host was 99.04% busy across the batch rounds, including other projects compiling at the same time. Use the raw samples to judge variability. Node SEA ranged from 256 to 8,113 ms per 500 orders. The new js-rust executable took 8,847 to 10,334 ms, while its predecessor took 44,006 to 51,149 ms. These measurements describe this machine under load. They give no estimate of idle-host latency or concurrent HTTP capacity.

The final median fell by 79.8% per order and process CPU time fell by 79.3%. Peak working set rose by 0.75 MiB. Two earlier series with the same current and baseline js-rust executable hashes measured [72.28 to 17.21 ms](results-batch-busy.json) and [102.74 to 18.48 ms](results-batch-repeat.json). The remaining gap is substantial. In the final series js-rust took 9.5 times the Node SEA time per order and 12.5 times the Bun time. The route alone took about 16 ms. It includes Axios, the Express handler, transformations, serialization and the return through the adapter. The phase totals cannot isolate one package.

### Where execution time went

[Collector diagnostics](results-gc.json) cover separate processes with 20 warmup orders, 100 measured orders and shutdown. Set `JS_RUST_TRACE_GC=1` when invoking the executable directly to see each collection on stderr. The comparison runners disable this diagnostic. The initial trace used the optimized shared crate with the original collector. It recorded 361 collections and 2,955,350 nodes across the snapshots. The new collector and property handling reduced that to 50 collections. Removing redundant copies during dynamic dispatch and shortening ordinary object reads brought the count to 26 collections and 294,689 nodes. These counts include startup and shutdown. Each diagnostic run was separate from the timing rounds.

- The compact compiler checks actual function and implementation boundaries before disabling optimization for a dense Rust item. This keeps the shared types optimized while protecting two oversized initializers in this application.
- The cycle collector visits each payload once per pass, counts repeated references and follows weak values only when their owner and key survive. After a large live scan it amortizes work over up to 65,536 drops. Growth of at least 4,096 live objects restores the original drop threshold. Explicit collection and program exit still collect immediately.
- Accessor lookups borrow just the requested entry and release the borrow before calling user code. Ordinary property reads can skip metadata for objects that have never been weak keys. Dynamic calls move matched arguments without cloning the callee for 15 unrelated patterns.

### Build and startup

[The build and launch report](results-30-execution.json) includes all three standalone files, their hashes, 33 correctness checks, 45 one-order runs and 27 startup probes. This separate launch series ran at 99.84% host utilization. The js-rust executable was 64,950,272 bytes. Its median launch to exit with one order was 614.55 ms and the ready probe was 633.65 ms. Independent launch medians fluctuate enough to reverse their order here. Use the in-process timers above for execution time.

The last compiler edit affected typed-array storage. The emitted Rust and executable remained byte-identical for this demo. Analysis and Rust emission missed the translation cache, while Cargo reused all 13 crates. That build took 506.71 s with a 494.2 MiB peak. The immediate unchanged rebuild hit both translation caches, reused all 13 crates and took 15.18 s with a 93.5 MiB peak. A preceding runtime change that rebuilt all 13 crates peaked at 1,388.4 MiB. The next dispatch edit rebuilt four crates and reused nine. These runs used a 3,800 MiB job cap and one Cargo worker. The build times depend on both machine load and which inputs changed.

## Archived 30-dependency results on Windows x64, 2026-12-16

[The measured build and all samples](results-30.json) used Node 24.15.0 as the reference, Node 26.14.0 for SEA, Bun 1.4.5, esbuild 0.27.4 and Rust 1.98.0. The two bundling routes shared 352 inputs and a 2,169,770-byte bundle. All 33 comparisons, 45 measured orders and 27 startup probes matched. The machine was 8.97% busy on average during the interleaved measurements.

| Program | File bytes | Build s | Peak build MiB | Ready ms | Order ms | CPU ms per order | One core | Peak RAM MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Node SEA | 102,103,368 | 2.04 | 563.6 | 120.82 | 128.39 | 62.50 | 46.16% | 59.62 |
| Bun | 117,592,576 | 2.79 | 522.9 | 107.62 | 121.70 | 46.88 | 37.75% | 50.26 |
| js-rust | 61,626,368 | 526.33 | 1,333.1 | 373.59 | 415.44 | 375.00 | 88.43% | 39.67 |

Ready, order and CPU times are medians of separate process launches. Each order includes startup. The process measurement includes user and kernel time. Windows reports CPU time in coarse increments on this host. Node SEA and Bun include 0.48 s of bundling. js-rust measured 160.66 s of frontend work, 11.71 s of Rust emission and 348.18 s in Cargo, with the balance in validation, serialization and other steps. Cargo could reuse dependency builds and compiled all 13 application units. This is a translation cache miss with preinstalled dependencies. The 3,800 MiB cap applies to the whole build job. The compiler itself was built separately under the same cap with a peak of 2,067.1 MiB.

The native program used the least resident memory and had the smallest executable. It used 6 times the CPU time of Node SEA and 8 times that of Bun on this workload. Startup alone took 343.75 CPU ms in the native program. Import and setup work is still the largest cost. There is no persistent server in this test.

### Cache and repeated runs

The same command completed in 5.99 s with a 93.8 MiB peak. Both translation stages hit, all 13 units were fresh and the executable digest matched. That saved 98.9% of the elapsed build time. To check reuse after invoking other programs or running tests in the same Cargo target directory, run `npm run compare -- --check-cache C:\tools\js-rust.exe C:\path\to\the\output`. This changes parent Cargo metadata, checks both translation stages and the crate counts, then checks the executable digest and the receipt from order 123. Changes to user code, toolchains or flags can still require rebuilding.

[The cache probe](results-cache.json) ran after 13 focused compiler tests and a build of the old application using the new compiler. It took 5.74 s and peaked at 93.6 MiB. The two translation stages hit, Cargo reused all 13 units and the binary digest matched. The [independent crate regression](../packages/compiler-rust/tests/native.rs) also edits a function, checks that some units rebuild while others are reused and compares the changed program to Node.

### Startup changes

The native object store indexes string keys on larger objects and preserves insertion order in the original property vector. The emitter builds distinct static data properties in source order and keeps the general path for duplicates, computed names and prototype setters. WeakMap lookups use the map and key identities. Dead entries are swept on growth and during garbage collection. The compiler also avoids unnecessary prototype and socket checks, and the runtime compares UTF-8 strings directly when possible.

[The same-source comparison](results-pair.json) replays the 15-dependency application from commit `5c0430bdcc`. The baseline digest matches [the archived report](results-after-tests.json). The new compiler built the unchanged sources with the same lockfile and options. After one warmup per executable, [the pair runner](compare_pair.py) alternated the order of ten pairs of launches for order 123. Each launch had to print the original receipt exactly. The archived entry point has no ready mode, so the difference measures startup plus one order.

| Native program on the 15-dependency input | Median wall ms | Median CPU ms | Peak RAM MiB | File bytes |
| --- | ---: | ---: | ---: | ---: |
| Previous compiler | 803.08 | 781.25 | 39.70 | 64,514,560 |
| Updated compiler | 405.59 | 390.63 | 39.30 | 61,209,088 |

The paired run saved 49.5% of wall time and 50.0% of CPU time. To repeat it, restore the archived application in a separate directory, install its locked dependencies, and rebuild it using the updated compiler. Pass the archived executable, new executable and archived report to `python -B compare_pair.py <before.exe> <after.exe> results-after-tests.json`. Keep the original executable because the runner checks its digest.

## Archived 15-dependency results on 2026-12-16

[Builds and original samples](results.json) came from an AMD Ryzen 5 3600 running Windows x64. The source oracle used Node 24.15.0. Node SEA 26.14.0 and Bun 1.4.5 used the same 2,152,064-byte esbuild 0.27.4 bundle with 346 inputs. Rust 1.98.0 built the native executable. Preinstalled toolchains and a shared Cargo dependency cache were available. All 33 output checks and all 45 timed launches matched.

| Executable | Bytes | MB | Build time including bundling | Peak build MiB | Cases | Median process ms | Min–max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Node SEA | 102,085,448 | 102.09 | 2.68 s | 563.3 | 11/11 | 2,553.90 | 650.17–4,714.15 |
| Bun | 117,573,632 | 117.57 | 2.98 s | 523.1 | 11/11 | 4,561.75 | 1,411.74–13,811.56 |
| js-rust | 64,514,560 | 64.51 | 1,416.74 s | 1,336.1 | 11/11 | 3,784.58 | 2,123.75–6,710.50 |

The native file was 36.8% smaller than Node SEA and 45.1% smaller than Bun. Build time was the largest cost. esbuild took 1.03 s of each packaging total. js-rust missed both translation caches and compiled all 13 application units (10 libraries, two bridges and the executable). An unchanged rebuild took 28.82 s, used 96.5 MiB at peak and returned the same SHA-256. Both translation caches hit and Cargo reused all 13 units. That saved 98.0% of elapsed time on this run. A source edit can invalidate some or all of those entries.

Other builds were active on the host. The large variation within each set of latency samples makes a speed ranking unreliable. The receipt checks, file sizes and hashes are independent of that timing noise.

### Execution-only repeat

[An independent replay](results-rerun.json) checked the same SHA-256 digests and all receipts again. Host CPU utilization averaged 99.56% during the timed launches. The change in relative order between Bun and js-rust illustrates why the samples cannot establish a stable speed advantage.

| Executable | Cases | Median process ms | Min–max ms |
| --- | ---: | ---: | ---: |
| Node SEA | 11/11 | 474.20 | 306.97–890.42 |
| Bun | 11/11 | 898.82 | 476.61–2425.84 |
| js-rust | 11/11 | 2136.44 | 1760.57–2522.87 |

### Full runner after the focused compiler tests

[The final run](results-after-tests.json) again passed 33 comparisons and 45 timed executions. Its host CPU utilization was 99.73% during timing. Node SEA took 11.59 s to package and peaked at 563.3 MiB. Bun took 11.96 s and peaked at 523.0 MiB. Both totals include 7.85 s for bundling.

js-rust reused both translation caches. The IR and Rust source matched the first run byte for byte. Cargo rebuilt ring, rustls, rustls-webpki, the runtime and all 13 application units in the shared build directory. The build took 1,081.94 s and peaked at 1,338.1 MiB. The immediate repeat took 16.01 s with a 96.7 MiB peak and reused all units. Each immediate repeat kept its binary hash. The two separate links produced executables of equal size with 12 different bytes, including a changed PE timestamp. Reuse of translated code alone cannot guarantee a fast or byte-identical relink.

| Executable | Cases | Median process ms | Min–max ms |
| --- | ---: | ---: | ---: |
| Node SEA | 11/11 | 363.28 | 261.17–883.02 |
| Bun | 11/11 | 373.66 | 248.45–2343.14 |
| js-rust | 11/11 | 1984.63 | 1705.16–2339.11 |

## What this workload caught

- An imported declaration can reference Node even when the application has no TypeScript project. The compiler keeps the type contract while avoiding injection of those indirect globals into plain JavaScript implementation inference. It recognizes built-in codecs, base64 functions, structured cloning and scheduler references in plain JavaScript, respecting local bindings.
- A JavaScript function may own a mutable lookup table. A computed read can produce a string even when JSDoc says number. The compiler carries the returned value across forwarding functions.
- A dependency can expose Web platform types through declarations. Standalone JavaScript can now resolve them while explicit project settings and strict TypeScript diagnostics remain in force.
- A string index beyond the end can produce `undefined` through a method return. Inferred local JavaScript constants now keep that possibility until the value is checked. This matters at the end of a multiline document.
- An inherited accessor needs the original receiver as `this`, including when a typed record crosses a dynamic boundary. Otherwise a request getter may lose its URL.

The [compiler tests](../packages/compiler-rust/tests/native.rs) cover these behaviors without the application dependencies. The application remains a separate integration check.
