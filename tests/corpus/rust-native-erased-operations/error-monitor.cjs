'use strict';
const { EventEmitter, errorMonitor, captureRejectionSymbol: rejection } = require('node:events');
const alias = require('events').errorMonitor;
const other = Symbol('events.errorMonitor');
console.log(typeof errorMonitor, errorMonitor === alias, other === alias, Symbol.keyFor(alias));
console.log(rejection === Symbol.for('nodejs.rejection'));
const emitter = new EventEmitter();
emitter.once(alias, err => console.log('monitor', err.message));
emitter.on(other, () => console.log('other'));
emitter.on('error', err => console.log('handler', err.message));
console.log(emitter.emit('error', new Error('one')));
console.log(emitter.emit('error', new Error('two')));
emitter.emit(other);
const unhandled = new EventEmitter();
unhandled.on(errorMonitor, err => console.log('observed', err.message));
try {
  unhandled.emit('error', new Error('three'));
} catch (err) {
  console.log('caught', err.message);
}
