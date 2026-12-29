'use strict';
// Unported shapes next to pino's logger prototype, raffel's logger Proxy and
// pino's tracing channel. Each
// branch runs only when selected, so the default path matches Node.
const { EventEmitter } = require('node:events');
const diagnostics = require('node:diagnostics_channel');

const proto = {
  get [Symbol.toStringTag] () { return 'Pino'; },
};
Object.setPrototypeOf(proto, EventEmitter.prototype);
const logger = Object.create(proto);
logger.on('x', () => {});
console.log('start', Object.prototype.toString.call(logger), logger.listenerCount('x'));

const report = (label, run) => {
  try {
    run();
    console.log(label, 'ran');
  } catch (error) {
    console.log(label, error.code, error.message);
  }
};
const mode = process.argv.length > 2 ? process.argv[2] : '';
if (mode === 'remove-all') report('remove-all', () => {
  logger.removeAllListeners('x');
  console.log('remaining', logger.listenerCount('x'));
});
if (mode === 'symbol-write') report('symbol-write', () => { proto[Symbol.toStringTag] = 'Other'; });
if (mode === 'proxy-own-keys') {
  const proxy = new Proxy({}, { ownKeys: () => ['a'] });
  report('proxy-own-keys', () => Object.keys(proxy));
}
if (mode === 'require-main') report('require-main', () => console.log(typeof require.main.filename));
if (mode === 'atomics-wait') {
  const state = new Int32Array(2);
  const shared = { state };
  report('atomics-wait', () => Atomics.wait(shared.state, 0, 1, 10));
}
if (mode === 'subtle-digest') {
  crypto.subtle.digest('SHA-256', new Uint8Array(1)).then(
    () => console.log('subtle-digest ran'),
    (error) => console.log('subtle-digest', error.code, error.message),
  );
}
if (mode === 'spawn-option') {
  const options = Object.assign({}, { argv0: 'renamed' });
  report('spawn-option', () => require('child_process').spawn('cmd.exe', [], options));
}
if (mode === 'trace-promise') {
  const channel = diagnostics.tracingChannel('refusals');
  report('trace-promise', () => channel.tracePromise(async () => 1, {}));
}
