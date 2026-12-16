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
assert(nodeArg && (rerun || bunArg), 'Expected compiler, Node SEA tool, Bun and optional output directory');
assert.equal(process.platform, 'win32', 'The memory measurement uses the Windows Job Object helper');
const tools = rerun ? [] : [compilerArg, nodeArg, bunArg].map(file => resolve(file));
const [compiler, node, bun] = tools;
for (const file of tools) assert(existsSync(file), 'Executable missing: ' + file);
const out = rerun ? resolve(nodeArg) : dest ? resolve(dest) : join(here, 'artifacts', String(Date.now()));
const reportPath = join(out, rerun ? 'rerun-' + Date.now() + '.json' : 'results.json');
assert(!existsSync(reportPath), 'Choose a new output directory');
mkdirSync(out, { recursive: true });
const env = { ...process.env, JS_RUST_LIMIT_MEMORY: '3800M', CARGO_BUILD_JOBS: '1',
  JS_RUST_TRANSLATION_CACHE: '1', NODE_ENV: 'production', NO_COLOR: '1' };
for (const key of ['FORCE_COLOR', 'NODE_OPTIONS', 'NODE_PATH', 'JS_RUST_TRACE_PHASES', 'JS_RUST_FUNCTION_PROFILE_OUT']) delete env[key];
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
  const rust = label === 'rust' || label === 'rustRepeat';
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
    result.sha256 = hashFile(file('rust'));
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

function compare(expected, actual, label) {
  assert(actual.equals(expected), label + ': expected ' + expected + ', got ' + actual);
}

const references = inputs.map(args => {
  const result = execute(process.execPath, [entry, ...args], here, false).stdout;
  const id = args[0] ?? '42';
  const total = Number(id) + 8;
  const length = total < 128 ? 2 : total < 16384 ? 3 : 4;
  const expected = '200 ' + id + '|pt-BR|&lt;red db&gt;|' + total
    + '|2024-02-29|3600000|application/json|' + length + 'B|true\n';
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
    report.outputs[lane] = { bytes: statSync(exe).size, sha256: digest, cases: references.length, samplesMs: [] };
    publish();
  }
  // Each executable is already warm. Rotate the order to reduce time bias.
  const cpu = () => cpus().reduce((acc, { times }) => ({
    idle: acc.idle + times.idle,
    total: acc.total + Object.values(times).reduce((a, b) => a + b, 0),
  }), { idle: 0, total: 0 });
  const start = cpu();
  const ref = references.find(row => row.args[0] === '123');
  for (let i = 0; i < 15; ++i) {
    for (let j = 0; j < lanes.length; ++j) {
      const name = lanes[(i + j) % lanes.length];
      const p = execute(copies[name], ref.args, cwd, true);
      compare(Buffer.from(ref.stdout), p.stdout, name);
      report.outputs[name].samplesMs.push(ms(p.elapsed));
    }
  }
  const end = cpu();
  report.hostBusyPercent = ms(100 * (1 - (end.idle - start.idle) / (end.total - start.total)));
  for (const name of lanes) {
    const row = report.outputs[name];
    const sorted = [...row.samplesMs].sort((a, b) => a - b);
    row.medianMs = sorted[7];
    row.minMs = sorted[0];
    row.maxMs = sorted.at(-1);
    console.log(name, row.bytes, row.cases, 'checks, median', row.medianMs, 'ms');
  }
  publish();
  console.log('Report', reportPath);
} finally {
  rmSync(temp, { recursive: true, force: true });
}
