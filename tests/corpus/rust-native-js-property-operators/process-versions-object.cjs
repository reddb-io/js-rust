'use strict';
// `process.versions` handed around as a value. SDK user agents probe it for
// other runtimes by computed name before they read the Node version.
const { versions, env } = require('node:process');

function runtimeName() {
  for (const runtime of ['deno', 'bun', 'llrt']) {
    if (versions[runtime]) return [runtime, versions[runtime]];
  }
  return ['nodejs', versions.node];
}
const [name, version] = runtimeName();
console.log(name, version === process.versions.node, typeof env);
console.log(Object.keys(versions).join());
console.log('v8' in versions, 'bun' in versions, Object.hasOwn(versions, 'uv'));
console.log(process.versions === versions, globalThis.process.versions === versions);

const { writable, enumerable, configurable } = Object.getOwnPropertyDescriptor(versions, 'node');
console.log(writable, enumerable, configurable);
try {
  versions.node = '0.0.0';
} catch (error) {
  console.log(error instanceof TypeError);
}
console.log(versions.node === version);
