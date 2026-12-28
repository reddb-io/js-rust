'use strict'
// Anonymous classes among the classes that a computed value can construct.
const registry = new Map();
function mixin(tag) {
  return class {
    constructor(value) { this.value = value; }
    get tag() { return tag; }
  };
}
class Named { constructor(value) { this.value = value; } }
registry.set('named', Named);
registry.set('anonymous', mixin('first'));
registry.set('list', [class { constructor(value) { this.listed = value; } }]);
function make(key, ...args) {
  const Type = registry.get(key);
  const Constructor = Array.isArray(Type) ? Type[0] : Type;
  return new Constructor(...args);
}
console.log(make('named', 1), make('anonymous', 2).tag, make('anonymous', 2).value, make('list', 3).listed);
console.log(JSON.stringify(registry.get('anonymous').name), JSON.stringify(registry.get('list')[0].name));
const { spawn } = require('child_process');
async function run(command, args) {
  const child = spawn(command, args, { stdio: 'pipe' });
  const started = typeof child.pid;
  const text = [];
  child.stdout.on('data', (chunk) => text.push(chunk.toString()));
  const code = await new Promise((resolve) => { child.on('close', resolve); child.on('error', (error) => resolve(error.code)); });
  return { started, code, text: text.join('') };
}
run('echo', ['hello']).then((result) => { console.log(result); return run('/no/such/program', []); }).then((result) => console.log(result));
