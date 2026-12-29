// @ts-nocheck
// @rust-only
// @no-engine
import p from 'node:process';
const result = p.stderr.write('a');
console.log(result, p.stdout.write('b'));
const f = () => p.stderr.write('c');
function g(): boolean { return p.stderr.write('d'); }
console.log(f(), g());
p.stderr.write('e', () => console.log('done'));
p.stdout.write(new Uint8Array([65]));
const stream = p.stderr;
stream.write('f');
p.stderr?.write('g');
p.stderr.write('h', (err: any) => console.log('error', err === null));
