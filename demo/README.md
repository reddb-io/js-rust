# One orders application, three standalone programs

This is an independent npm application with its own [manifest](package.json) and lockfile. It imports 15 runtime dependencies from plain ESM and CommonJS. It has no TypeScript configuration, compiler profile or package-specific replacement. Use it to expose interactions between packages. When a failure appears, reduce it to a language or platform behavior, add a dependency-free regression against Node, and fix that behavior in the compiler or runtime. Never select an implementation by package name, path, version, or expected receipt.

## What runs

[The entry point](index.mjs) signs a fixture order ID and verifies it with jose. [The order module](order.cjs) sends the decoded ID through an Axios interceptor and an in-memory adapter to an Express 5 parameterized route. The adapter uses qs and cookie. The route reads a YAML document, adds a fee with Lodash, crosses leap day with date-fns and Day.js, escapes a query value with escape-html, and uses ms and mime-types. A protobufjs writer and reader round-trip two unsigned integers. fast-deep-equal compares the result and bytes formats the wire length. Axios decodes the JSON response before the program prints the receipt.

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
200 123|pt-BR|&lt;red db&gt;|131|2024-02-29|3600000|application/json|3B|true
```

## What is measured

- Node SEA and Bun compile the same CommonJS bundle produced by esbuild from the entry point. Charge each the bundle time and take the higher peak across its two sequential steps. js-rust consumes the original JavaScript files directly with `build index.mjs --no-engine --compact`. The runner rejects an embedded engine, external FFI, binary packing, a project file or ignored semantic diagnostics.
- Each build runs serially in a Windows Job Object with a 3,800 MiB commit limit (3,984,588,800 bytes) for the command and its descendants. Cargo uses one worker. Peak committed memory differs from resident memory. Timings include the launcher, exclude dependency installation and compiler construction, and reflect the local caches. The runner repeats the Rust command unchanged and checks the binary SHA-256.
- The runner checks the source output against an independent receipt formula, then checks all three executable copies in temporary directories outside the project with an empty working directory and search path. Eleven inputs per executable give 33 comparisons. The default and explicit IDs 0, 7, 42, 119, 120, 123, 1000, 16375, 16376 and 65535 cover both sides of two Protobuf varint boundaries after adding 8.
- Fifteen additional runs per executable use order 123, rotate the order of the three programs and verify each result. Wall time spans process creation through exit, including initialization and one order with warm filesystem caches. These samples measure CLI latency. Server throughput requires a separate test. Sizes count the executable alone in decimal MB.

## Windows results on 2026-12-16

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

- A dependency can expose Web platform types through declarations. Standalone JavaScript can now resolve them while explicit project settings and strict TypeScript diagnostics remain in force.
- A string index beyond the end can produce `undefined` through a method return. Inferred local JavaScript constants now keep that possibility until the value is checked. This matters at the end of a multiline document.
- An inherited accessor needs the original receiver as `this`, including when a typed record crosses a dynamic boundary. Otherwise a request getter may lose its URL.

The [compiler tests](../packages/compiler-rust/tests/native.rs) cover these behaviors without the application dependencies. The application remains a separate integration check.
