# Native size and compatibility checks

Windows x64, 2026-12-16. Rust 1.98.0, Node 24.15.0 as the reference. Each native build ran separately inside a Windows Job Object with a 3,800 MiB limit and one Cargo worker. The job peak covers the compiler and its descendants. The executables report `engine: none`, no external FFI and no ignored semantic diagnostics.

## CLI executables

The CLI measurements and executable hashes are from compiler checkpoint `35680cdfa7`. The package compatibility changes below were tested separately. The two CLI binaries were rehashed after the follow-up. They have not been rebuilt with those changes.

| Entry | Previous release (MB) | Linked (MB) | UPX (MB) | Build peak (MiB) | Elapsed | Removed functions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Raffel MCP 1.1.112 | 221.72 | 217.44 | 50.14 | 2,880.3 | 46m 09s | 7,797 / 47,006 |
| Recker 1.0.103 | 349.91 | 351.33 | 78.02 | 2,547.0 | 60m 04s | 6,792 / 50,840 |

One MB is 1,000,000 bytes. One MiB is 1,048,576 bytes. [Exact bytes, revisions, SHA-256 digests and command arguments](cli-sizes.json) include the [previous Node SEA, Bun and Rust results](../library-sizes/README.md). Only the compressed outputs meet the 100 MB target. The linked Recker file grew by 1.42 MB. Applying UPX only to the native executable makes a direct size ranking against uncompressed packages misleading.

`--compact` traces reachable Rust functions before emitting the inter-crate imports. It partitions the source and limits optimization of large dispatch tables. `--pack` runs [UPX 5.3.1](https://github.com/upx/upx/releases/tag/v5.3.1) separately, checks the output with `upx -t` and keeps the original Cargo executable intact. Startup cost and application memory after decompression are unmeasured.

The measured jobs missed both translation caches and rebuilt all 51 and 75 application units respectively. Previously built toolchain and runtime dependencies were available. After a CommonJS symbol fix for Recker, the Raffel repeat reused 51 units and produced the same SHA-256 digest. For each CLI we copied the packed file alone to a temporary location, cleared PATH, used an empty working directory and compared exit status and stdout/stderr hashes to the earlier Node runs. Coverage includes `--help` and `--version` on Raffel and `--help` and `version short` on Recker. Server, network and other commands remain unverified.

## Package matrix after the compatibility changes

[Current results](results-current.json) include size, SHA-256 and job peak for each executable, plus the first failure for each unsuccessful case. All 36 Node references completed. The Rust compiler linked 21 executables. Of those, 15 matched Node and six failed in execution. The remaining 15 failed during compilation. All 12 previous passes still passed. The five new executables are dotenv, mime-types, qs, Axios and Express. The debug case also started matching Node. The 53 selected compiler tests passed, including strict TypeScript and standalone JavaScript checks. This run did not include the two full workspace test lanes.

| Case | Linked MB | Job peak MiB | Observed behavior in an empty directory with PATH cleared |
| --- | ---: | ---: | --- |
| Axios 1.13.6 | 25.17 | 3,235.9 | Access to `Symbol.iterator` failed before the first URL was printed. The isolated qs case reports the same error. |
| Express 5.1.0 | 30.44 | 3,655.6 | Reading `slice` on undefined failed before the route and settings check printed its result. |
| jose 6.3.1 | 13.43 | 677.7 | Matched the HS256 token, verified payload and error for the modified signature. |

The 36 builds ran sequentially with `--no-engine --compact`, without UPX. The largest job peak was Express. The test compares the exit status, standard output and standard error. It does not exercise a live HTTP server or make AWS requests. The S3 client case now reaches a static `Symbol.hasInstance` method in Smithy. The CDK CLI stops at `process.setSourceMapsEnabled`.

| Outcome | Cases |
| --- | --- |
| Matched Node | jose, jose-base64, dotenv, debug, yaml, kleur, nanoid, mime-types, fast-deep-equal, escape-html, bytes, ms, cookie, lodash-array, protobufjs |
| Failed during execution | ajv, date-fns, qs, axios, express, dayjs |
| Failed during compilation | aws-s3, aws-cdk, zod, uuid, commander, chalk, minimist, validator, marked, tslib, p-limit, picomatch, nanoevents, lodash, semver |

## Baseline at `35680cdfa7`

[Results and first errors](results.json) cover 36 entry programs across 34 packages. All Node references exited successfully. 16 native executables linked, 12 matched the reference, four failed at runtime and 20 stopped during compilation. Every linked executable was byte-identical on the repeat run. `peakMiB` is the first measured build and `repeatPeakMiB` is the follow-up with existing caches after the symbol fix. Each run used `--compact --no-engine` without UPX. Coverage is limited to the checked-in inputs.

| Outcome | Cases |
| --- | --- |
| Matched Node | jose, jose-base64, yaml, kleur, nanoid, fast-deep-equal, escape-html, bytes, ms, cookie, lodash-array, protobufjs |
| Failed during execution | debug, ajv, date-fns, dayjs |
| Failed during compilation | aws-s3, aws-cdk, zod, uuid, commander, chalk, dotenv, minimist, validator, marked, tslib, p-limit, mime-types, qs, picomatch, nanoevents, axios, express, lodash, semver |

The JOSE test signs an HS256 JWT, checks the full deterministic token and decoded subject, and checks rejection of a modified signature. The native implementation supports a subset of Web Crypto HMAC. The Nano ID check observes length only. The Lodash pass uses direct imports of `sum` and `chunk`. The full Lodash import failed. The [AWS CLI](https://github.com/aws/aws-cli) is a Python project. The JavaScript probes use the [AWS CDK CLI](https://github.com/aws/aws-cdk-cli) with `--version` and construct an S3 SDK command locally. Neither probe makes an AWS service request.

The [original 33 investigation sites](investigation.csv) cover 14 Axios and 19 Express locations from `diagnose --linked --max-units 10000`. The two `build` rows were directly observed in the baseline builds and both have since cleared. The other rows are hypotheses from isolated analysis and may share causes. We grouped by input, source and range and excluded generic reports of uninstantiated variables, unlowered bindings and missing call targets. The linked scan covered all 62 Axios units and 136 Express units.

## Reproduction

Run from the repository root with the paths to a built Rust driver and the same CLI checkouts and dependencies as in the [original comparison](../library-sizes/README.md). Set `JS_RUST_UPX` to the UPX executable or place it on PATH. Use an empty scratch directory outside the repository to isolate npm resolution.

```powershell
$env:JS_RUST_LIMIT_MEMORY = "3800M"
$env:CARGO_BUILD_JOBS = "1"
$env:JS_RUST_TRANSLATION_CACHE = "1"
$env:NODE_ENV = "production"
$env:LOG_FORMAT = "json"
$env:NO_COLOR = "1"
node scripts/run-resource-limited.mjs -- $compiler build "$raffel/src/mcp/cli.ts" --project "$raffel/tsconfig.json" --no-engine --compact --pack --env-default LOG_FORMAT=json --out "$scratch/raffel.exe"
node scripts/run-resource-limited.mjs -- $compiler build "$recker/src/cli/bootstrap.ts" --project "$recker/tsconfig.json" --no-engine --compact --pack --out "$scratch/recker.exe"

$bench = "benchmarks/native-comparison/compatibility"
Copy-Item "$bench/cases" "$scratch/cases" -Recurse
Copy-Item "$bench/run.mjs" "$scratch/run.mjs"
npm ci --ignore-scripts --include=dev --prefix "$scratch/cases"
node "$scratch/run.mjs" $compiler "$scratch/results"
node scripts/run-resource-limited.mjs -- $compiler diagnose "$scratch/cases/axios.cjs" --project "$scratch/cases/axios.config.json" --linked --max-units 10000 --out "$scratch/results/axios.diag.json"
node scripts/run-resource-limited.mjs -- $compiler diagnose "$scratch/cases/express.cjs" --linked --max-units 10000 --out "$scratch/results/express.diag.json"
```

The matrix runner accepts optional case names after the destination, writes each build log and a JSON report, and saves expected and actual output on execution failures. It copies the extensionless CDK launcher byte for byte to a sibling `.cjs` file in the scratch install. Each run writes its own results. Use a second destination for a repeat measurement.
