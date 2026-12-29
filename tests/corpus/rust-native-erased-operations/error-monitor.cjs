'use strict';
const { EventEmitter, errorMonitor, captureRejectionSymbol: rejection } = require('node:events');
const alias = require('events').errorMonitor;
const other = Symbol('events.errorMonitor');
console.log(typeof errorMonitor, errorMonitor === alias, other === alias, Symbol.keyFor(alias));
console.log(rejection === Symbol.for('nodejs.rejection'));
const emitter = new EventEmitter();
emitter.once(alias, err => console.log('monitor', err.message));
const onOther = () => console.log('other');
emitter.on(other, onOther);
emitter.on('error', err => console.log('handler', err.message));
const names = emitter.eventNames();
console.log(names[0] === 'error', names[1] === alias, names[2] === other);
console.log(emitter.emit('error', new Error('one')));
console.log(emitter.emit('error', new Error('two')));
emitter.emit(other);
emitter.off(other, onOther);
console.log(emitter.listenerCount(alias), emitter.listenerCount(other), emitter.emit(other));
const unhandled = new EventEmitter();
unhandled.on(errorMonitor, err => console.log('observed', err.message));
try {
  unhandled.emit('error', new Error('three'));
} catch (err) {
  console.log('caught', err.message);
}
