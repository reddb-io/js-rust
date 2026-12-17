// Usage from demo/: npm run compare -- <js-rust.exe> <node26.exe> <bun.exe> [output]
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { cpus, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('.', import.meta.url));
const repo = resolve(here, '..');
const entry = join(here, 'index.mjs');
const limiter = join(repo, 'scripts/run-resource-limited.mjs');
const [compilerArg, nodeArg, bunArg, dest] = process.argv.slice(2);
const rerun = compilerArg === '--rerun';
const probe = compilerArg === '--check-cache';
assert(nodeArg && (rerun || bunArg), 'Expected compiler, Node SEA tool, Bun and optional output directory');
assert.equal(process.platform, 'win32', 'The memory measurement uses the Windows Job Object helper');
const tools = (rerun ? [] : probe ? [nodeArg] : [compilerArg, nodeArg, bunArg]).map(file => resolve(file));
const [compiler, node, bun] = tools;
for (const file of tools) assert(existsSync(file), 'Executable missing: ' + file);
const out = probe ? resolve(bunArg) : rerun ? resolve(nodeArg) : dest ? resolve(dest) : join(here, 'artifacts', String(Date.now()));
const reportPath = join(out, probe ? 'cache-' + Date.now() + '.json' : rerun ? 'rerun-' + Date.now() + '.json' : 'results.json');
assert(!existsSync(reportPath), 'Choose a new output directory');
mkdirSync(out, { recursive: true });
const env = { ...process.env, JS_RUST_LIMIT_MEMORY: '3800M', CARGO_BUILD_JOBS: '1',
  JS_RUST_TRANSLATION_CACHE: '1', NODE_ENV: 'production', NO_COLOR: '1' };
for (const key of ['FORCE_COLOR', 'NODE_OPTIONS', 'NODE_PATH', 'JS_RUST_TRACE_PHASES', 'JS_RUST_TRACE_GC', 'JS_RUST_FUNCTION_PROFILE_OUT']) delete env[key];
const sha = data => createHash('sha256').update(data).digest('hex');
const hashFile = file => sha(readFileSync(file));
const ms = t => Number(t.toFixed(2));
const lanes = ['node', 'bun', 'rust'];
const file = name => join(out, name + '.exe');
const bundle = join(out, 'bundle.cjs');
const sea = join(out, 'sea.json');
const inputs = [[], ['0'], ['7'], ['42'], ['119'], ['120'], ['123'], ['1000'], ['16375'], ['16376'], ['65535']];
const read = path => JSON.parse(readFileSync(path, 'utf8'));
const pkg = read(join(here, 'package.json'));

function build(label, cmd, args) {
  const rust = label.startsWith('rust');
  const start = performance.now();
  const p = spawnSync(process.execPath, [limiter, '--', cmd, ...args], {
    cwd: repo, env: rust ? { ...env, JS_RUST_TRACE_PHASES: '1' } : env, encoding: 'utf8', windowsHide: true, maxBuffer: 32 * 1024 * 1024,
  });
  const seconds = ms((performance.now() - start) / 1000);
  if (p.error) throw p.error;
  writeFileSync(join(out, label + '.log'), p.stderr + p.stdout);
  const peak = /job peak ([\d.]+) MiB \/ 3800\.0 MiB/.exec(p.stderr);
  assert.equal(p.status, 0, label + ' build failed\n' + p.stderr.slice(-1800));
  assert(peak && +peak[1] > 0 && +peak[1] <= 3800, 'Missing or invalid Job Object measurement');
  const result = { seconds, peakMiB: +peak[1] };
  if (rust) {
    const metadata = JSON.parse(p.stdout);
    assert.equal(metadata.engine, 'none');
    assert.equal(metadata.compact, true);
    assert.equal(metadata.project, null);
    for (const flag of ['packed', 'externalFfi', 'semanticDiagnosticsAccepted']) assert.equal(metadata[flag], false);
    const cache = /translation cache analysis=(\w+) rust=(\w+)/.exec(p.stderr);
    const crates = /crates built=(\d+) fresh=(\d+)/.exec(p.stderr);
    if (cache) result.cache = { analysis: cache[1], rust: cache[2] };
    if (crates) result.crates = { built: +crates[1], reused: +crates[2] };
    result.sha256 = hashFile(file(label === 'rustParent' ? label : 'rust'));
  }
  console.log(label, result);
  return result;
}

function execute(cmd, argv, cwd, isolated) {
  const start = performance.now();
  const p = spawnSync(cmd, argv, {
    cwd, env: isolated ? { ...env, PATH: '' } : env,
    timeout: 30000, windowsHide: true,
  });
  const elapsed = performance.now() - start;
  if (p.error) throw p.error;
  assert.equal(p.status, 0, cmd + ' ' + argv.join(' ') + '\n' + p.stderr.toString().slice(0, 800));
  assert.equal(p.stderr.length, 0, p.stderr.toString().slice(0, 600));
  return { stdout: p.stdout, elapsed };
}

function summary(samples) {
  const metrics = {};
  for (const key of Object.keys(samples[0])) {
    const sorted = samples.map(s => s[key]).sort((a, b) => a - b);
    metrics[key] = { median: sorted[Math.floor(sorted.length / 2)], min: sorted[0], max: sorted.at(-1) };
  }
  return metrics;
}

function measure(cmd, ref, cwd) {
  const run = spawnSync('python', ['-I', join(here, 'measure.py'), cmd, cwd, ...ref.args], {
    cwd: here, env, encoding: 'utf8', windowsHide: true, timeout: 75000,
  });
  if (run.error) throw run.error;
  assert.equal(run.status, 0, run.stderr);
  const { stdout, ...sample } = JSON.parse(run.stdout);
  assert.equal(stdout, ref.stdout, cmd);
  assert(sample.wallMs > 0 && sample.cpuMs >= 0 && sample.peakWorkingBytes > 0 && sample.peakCommitBytes > 0);
  return sample;
}

function compare(expected, actual, label) {
  assert(actual.equals(expected), label + ': expected ' + expected + ', got ' + actual);
}

// Require each direct dependency to be imported by the actual application.
const imported = new Set();
for (const name of ['index.mjs', 'order.cjs']) {
  const source = readFileSync(join(here, name), 'utf8');
  for (const match of source.matchAll(/(?:from |require\()['"]([^'"]+)['"]/g)) {
    if (!match[1].startsWith('.') && !match[1].startsWith('node:')) imported.add(match[1].split('/')[0]);
  }
}
assert.equal(imported.size, 30);
assert.deepEqual([...imported].sort(), Object.keys(pkg.dependencies).sort());

const references = inputs.map(args => {
  const result = execute(process.execPath, [entry, ...args], here, false).stdout;
  const id = args[0] ?? '42';
  const total = Number(id) + 8;
  const length = total < 128 ? 2 : total < 16384 ? 3 : 4;
  const expected = '200 ' + id + '|pt-BR|&lt;red db&gt;|' + total
    + '|2024-02-29|3600000|application/json|' + length + 'B|true|/orders/' + id
    + '|receipt%20' + id + '.json|receipt\\.json|utf-8|json|json|Accept, Cookie|'
    + (length - 1) + '|true|true|OK|orders 12\n';
  compare(Buffer.from(expected), result, 'Node source');
  return { args, stdout: result.toString() };
});
const report = {
  platform: process.platform + '-' + process.arch, measuredAt: new Date().toISOString(),
  capMiB: 3800, workers: 1, directDependencies: Object.keys(pkg.dependencies).length,
  lockSha256: hashFile(join(here, 'package-lock.json')),
  sources: Object.fromEntries(['index.mjs', 'order.cjs'].map(n => [n, hashFile(join(here, n))])),
  reference: process.version, references, outputs: {},
};
function publish() {
  writeFileSync(reportPath, JSON.stringify(report, null, 2) + '\n');
}

// Reproduce a driver launched by a different Cargo package. This probe also
// works after a test suite exercises other programs in the same Cargo cache.
function verifyParentChange() {
  const previous = read(join(out, 'results.json'));
  for (const key of ['platform', 'lockSha256', 'sources', 'references', 'compilerSha256']) {
    assert.deepEqual(report[key], previous[key], 'Cache probe changed ' + key);
  }
  const expected = previous.builds.rustRepeat;
  const count = expected.crates.reused + expected.crates.built;
  assert(count > 0);
  Object.assign(env, {
    CARGO_MANIFEST_DIR: join(out, 'other-project'), CARGO_PKG_NAME: 'other-parent',
    CARGO_PKG_VERSION: '0.2.0', CARGO_CFG_TARGET_ARCH: 'x86_64', OUT_DIR: join(out, 'other-build'),
  });
  const result = build('rustParent', compiler, ['build', entry, '--no-engine', '--compact', '--out', file('rustParent')]);
  assert.deepEqual(result.cache, { analysis: 'hit', rust: 'hit' });
  assert.deepEqual(result.crates, { built: 0, reused: count });
  assert.equal(result.sha256, expected.sha256);
  const ref = references.find(row => row.args[0] === '123');
  compare(Buffer.from(ref.stdout), execute(file('rustParent'), ref.args, out, true).stdout, 'parent');
  report.originalRun = previous.measuredAt;
  report.builds = { rustParent: result };
  publish();
}

if (probe) {
  report.compilerSha256 = hashFile(compiler);
  verifyParentChange();
  console.log('Report', reportPath);
  process.exit(0);
}
if (rerun) {
  const prior = read(join(out, 'results.json'));
  for (const key of ['platform', 'lockSha256', 'sources', 'references']) {
    assert.deepEqual(report[key], prior[key], 'Mismatch against original run for ' + key);
  }
  for (const lane of lanes) assert.equal(hashFile(file(lane)), prior.outputs[lane].sha256, lane);
  report.originalRun = prior.measuredAt;
} else {
  buildAll();
}

function buildAll() {
  report.compilerSha256 = hashFile(compiler);
  report.versions = {
    reference: process.version, node: execute(node, ['--version'], here, false).stdout.toString().trim(),
    bun: execute(bun, ['--version'], here, false).stdout.toString().trim(), esbuild: pkg.devDependencies.esbuild,
  };
  report.builds = {};
  const esbuild = join(here, 'node_modules/esbuild/bin/esbuild');
  report.builds.bundle = build('bundle', process.execPath, [esbuild, entry, '--bundle', '--platform=node', '--format=cjs',
    '--target=node24', '--legal-comments=inline', '--outfile=' + bundle, '--metafile=' + join(out, 'meta.json')]);
  report.builds.bundle.bytes = statSync(bundle).size;
  report.builds.bundle.files = Object.keys(read(join(out, 'meta.json')).inputs).length;
  writeFileSync(sea, JSON.stringify({ main: bundle, mainFormat: 'commonjs', output: file('node'),
    disableExperimentalSEAWarning: true, useCodeCache: false }));
  publish();
  report.builds.node = build('node', node, ['--build-sea', sea]);
  publish();
  report.builds.bun = build('bun', bun, ['build', bundle, '--compile', '--outfile', file('bun'),
    '--no-compile-autoload-dotenv', '--no-compile-autoload-bunfig']);
  publish();
  const rustArgs = ['build', entry, '--no-engine', '--compact', '--out', file('rust')];
  report.builds.rust = build('rust', compiler, rustArgs);
  publish();
  report.builds.rustRepeat = build('rustRepeat', compiler, rustArgs);
  const repeat = report.builds.rustRepeat;
  assert.deepEqual(repeat.cache, { analysis: 'hit', rust: 'hit' });
  assert.equal(repeat.crates.built, 0);
  assert(repeat.crates.reused > 0);
  assert.equal(report.builds.rust.sha256, report.builds.rustRepeat.sha256, 'Unchanged rebuild changed the executable');
  publish();
}

// Move each program away from the source tree. Each copy has no siblings,
// a separate empty working directory and no executable search path.
const temp = mkdtempSync(join(tmpdir(), 'orders-comparison-'));
try {
  const copies = {};
  const cwd = join(temp, 'empty');
  mkdirSync(cwd);
  for (const lane of lanes) {
    const dir = join(temp, lane);
    mkdirSync(dir);
    const exe = join(dir, 'app.exe');
    copies[lane] = exe;
    copyFileSync(file(lane), exe);
    const digest = hashFile(file(lane));
    assert.equal(hashFile(exe), digest);
    for (const ref of references) {
      compare(Buffer.from(ref.stdout), execute(exe, ref.args, cwd, true).stdout, lane + ' ' + ref.args);
    }
    report.outputs[lane] = { bytes: statSync(exe).size, sha256: digest, cases: references.length, samples: [], startup: [] };
    publish();
  }
  // Each executable is already warm. Rotate the order to reduce time bias.
  const cpu = () => cpus().reduce((acc, { times }) => ({
    idle: acc.idle + times.idle,
    total: acc.total + Object.values(times).reduce((a, b) => a + b, 0),
  }), { idle: 0, total: 0 });
  const ref = references.find(row => row.args[0] === '123');
  const ready = { args: ['--ready'], stdout: 'ready\n' };
  compare(Buffer.from(ready.stdout), execute(process.execPath, [entry, ...ready.args], here, false).stdout, 'ready');
  // Interleave ready and full launches. Rotate the first lane independently
  // from the mode so a noisy period does not affect a single group.
  report.schedule = 'interleaved';
  const start = cpu();
  for (let i = 0; i < 15; ++i) {
    const modes = i % 5 < 3 ? (i % 2 ? [ref, ready] : [ready, ref]) : [ref];
    for (const mode of modes) {
      for (let j = 0; j < lanes.length; ++j) {
        const name = lanes[(i + j + (mode === ready ? 1 : 0)) % lanes.length];
        const row = report.outputs[name];
        const samples = mode === ready ? row.startup : row.samples;
        samples.push(measure(copies[name], mode, cwd));
      }
    }
  }
  const end = cpu();
  report.hostBusyPercent = ms(100 * (1 - (end.idle - start.idle) / (end.total - start.total)));
  for (const name of lanes) {
    const row = report.outputs[name];
    row.metrics = summary(row.samples);
    row.startupMetrics = summary(row.startup);
    const sum = key => row.samples.reduce((total, sample) => total + sample[key], 0);
    row.corePercent = ms(100 * sum('cpuMs') / sum('wallMs'));
    console.log(name, row.bytes, row.cases, 'checks, median ms', row.metrics.wallMs.median,
      'CPU ms', row.metrics.cpuMs.median, 'peak MiB', ms(row.metrics.peakWorkingBytes.max / 2 ** 20));
  }
  publish();
  console.log('Report', reportPath);
} finally {
  rmSync(temp, { recursive: true, force: true });
}
