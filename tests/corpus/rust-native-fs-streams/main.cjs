'use strict';
// `fs.createReadStream` with options, events, errors, `fs` overrides and a subclass.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { pipeline, Transform } = require('node:stream');
const { pathToFileURL } = require('node:url');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'js-rust-fs-'));
const file = path.join(dir, 'input.txt');
const big = path.join(dir, 'big.bin');
fs.writeFileSync(file, 'alpha beta gamma');
fs.writeFileSync(big, Buffer.alloc(200000, 'abcdefg'));

const events = (stream, name, done) => {
  const seen = [];
  for (const event of ['open', 'ready', 'end', 'finish', 'close']) {
    stream.on(event, (value) => seen.push(value === undefined ? event : `${event}:${typeof value}`));
  }
  stream.on('error', (error) => seen.push(`error:${error.code}:${error.syscall}:${path.basename(error.path ?? '')}`));
  stream.on('close', () => { console.log(name, seen.join(' ')); done?.(); });
  return stream;
};

const steps = [
  (next) => {
    const stream = events(fs.createReadStream(file), 'plain', next);
    console.log(stream.fd, path.basename(stream.path), stream.flags, stream.mode, stream.start, stream.end, stream.pos, stream.bytesRead, stream.pending, stream.autoClose);
    console.log(stream instanceof fs.ReadStream, stream.constructor.name, stream.readableHighWaterMark, stream.readableFlowing);
    stream.on('open', (fd) => console.log('fd', fd === stream.fd, stream.pending));
    stream.on('data', (chunk) => console.log('data', chunk, stream.bytesRead));
    stream.on('end', () => console.log('ended', stream.bytesRead, typeof stream.fd));
  },
  (next) => {
    let text = '';
    const stream = events(fs.createReadStream(file, { encoding: 'utf8', start: 6, end: 9 }), 'range', next);
    stream.on('data', (chunk) => { text += chunk; });
    stream.on('end', () => console.log('range', text, stream.pos, stream.bytesRead));
  },
  (next) => {
    const sizes = [];
    const stream = events(fs.createReadStream(big), 'big', next);
    stream.on('data', (chunk) => sizes.push(chunk.length));
    stream.on('end', () => console.log('sizes', sizes.join(' ')));
  },
  (next) => {
    const sizes = [];
    const stream = events(fs.createReadStream(file, { highWaterMark: 5 }), 'small', next);
    stream.on('data', (chunk) => sizes.push(String(chunk)));
    stream.on('end', () => console.log(sizes));
  },
  (next) => { events(fs.createReadStream(path.join(dir, 'missing')), 'missing', next); },
  (next) => {
    const stream = events(fs.createReadStream(big, 'latin1'), 'destroyed', next);
    stream.once('data', (chunk) => { console.log(typeof chunk, chunk.length); stream.destroy(); });
  },
  (next) => {
    const stream = events(fs.createReadStream(pathToFileURL(file), { autoClose: false }), 'open file');
    stream.resume();
    stream.on('end', () => {
      setImmediate(() => {
        console.log('still open', typeof stream.fd, stream.destroyed, stream.autoClose);
        stream.close((error) => { console.log('closed', error, stream.fd); next(); });
      });
    });
  },
  (next) => {
    const fd = fs.openSync(file, 'r');
    const stream = events(fs.createReadStream('ignored', { fd, start: 11 }), 'descriptor', next);
    console.log(stream.path, stream.pending, stream.fd === fd);
    stream.on('data', (chunk) => console.log(chunk.toString()));
  },
  async (next) => {
    let count = 0;
    for await (const chunk of fs.createReadStream(big, { highWaterMark: 50000 })) count += chunk.length;
    console.log('for await', count);
    next();
  },
  (next) => {
    const upper = new Transform({ transform(chunk, _, done) { done(null, String(chunk).toUpperCase()); } });
    const target = fs.createWriteStream(path.join(dir, 'upper.txt'));
    pipeline(fs.createReadStream(file), upper, target, (error) => {
      console.log('pipeline', error, target.bytesWritten, fs.readFileSync(path.join(dir, 'upper.txt'), 'utf8'));
      next();
    });
  },
  (next) => {
    for (const [target, options] of [[7], [file, 7], [file, { start: 'x' }], [file, { start: 5, end: 2 }], [file, { start: -1 }], [file, { start: 1.5 }], [file, { encoding: 'nope' }], [file, { fd: 'x' }], [file, { fs: {} }], [null]]) {
      try {
        fs.createReadStream(target, options);
        console.log('no error');
      } catch (error) {
        console.log(error.name, error.code, error.message);
      }
    }
    next();
  },
  (next) => {
    const calls = [];
    const own = {
      open(name, flags, mode, done) { calls.push(`open ${path.basename(name)} ${flags} ${mode}`); fs.open(name, flags, mode, done); },
      read(fd, buffer, offset, length, position, done) { calls.push(`read ${offset} ${length} ${position}`); fs.read(fd, buffer, offset, length, position, done); },
      close(fd, done) { calls.push('close'); fs.close(fd, done); },
    };
    const stream = events(fs.createReadStream(file, { fs: own, highWaterMark: 10 }), 'own fs', () => { console.log(calls); next(); });
    stream.resume();
  },
  (next) => {
    class Counted extends fs.ReadStream {
      constructor(name, options) { super(name, options); this.chunks = 0; }
      push(chunk) { if (chunk) this.chunks += 1; return super.push(chunk); }
    }
    const stream = new Counted(big, { highWaterMark: 70000 });
    stream.resume();
    stream.on('close', () => { console.log('subclass', stream.chunks, stream.bytesRead, stream instanceof fs.ReadStream); next(); });
  },
  () => { fs.rmSync(dir, { recursive: true }); console.log('done'); },
];
let index = 0;
const next = () => { const step = steps[index++]; if (step) step(next); };
next();
