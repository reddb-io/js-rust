'use strict';
// `fs.createWriteStream` with options, events and errors.
const fs = require('fs');
const os = require('os');
const path = require('path');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'js-rust-fs-'));
const file = path.join(dir, 'out.txt');
const text = () => fs.readFileSync(file, 'utf8');
const events = (stream, name, done) => {
  const seen = [];
  for (const event of ['open', 'ready', 'drain', 'finish', 'close']) {
    stream.on(event, (value) => seen.push(value === undefined ? event : `${event}:${typeof value}`));
  }
  stream.on('error', (error) => seen.push(`error:${error.code}:${error.syscall}`));
  stream.on('close', () => { console.log(name, seen.join(' ')); done?.(); });
  return stream;
};
const steps = [
  (next) => {
    const stream = events(fs.createWriteStream(file), 'plain', () => { console.log(text(), stream.bytesWritten, stream.pos); next(); });
    console.log(stream.fd, stream.flags, stream.mode, stream.start, stream.pos, stream.bytesWritten, stream.pending, stream.flush, stream.writableHighWaterMark);
    console.log(stream instanceof fs.WriteStream, stream.constructor.name);
    console.log(stream.write('one '), stream.write(Buffer.from('two ')), stream.write('746872656520', 'hex'));
    stream.end('four', () => console.log('end callback'));
  },
  (next) => {
    const stream = events(fs.createWriteStream(file, { flags: 'a' }), 'append', () => { console.log(text()); next(); });
    stream.end('!');
  },
  (next) => {
    const stream = events(fs.createWriteStream(file, { flags: 'r+', start: 4 }), 'inside', () => { console.log(text(), stream.pos); next(); });
    stream.write('T');
    stream.write('W');
    stream.end('O');
  },
  (next) => {
    const stream = events(fs.createWriteStream(file, { highWaterMark: 4 }), 'drained', () => { console.log(text()); next(); });
    let count = 0;
    const more = () => {
      while (count < 6) {
        count += 1;
        if (!stream.write(`${count}..`)) { stream.once('drain', more); return; }
      }
      stream.end();
    };
    more();
  },
  (next) => {
    const stream = events(fs.createWriteStream(file, { flags: 'wx' }), 'exclusive', next);
    stream.write('x', (error) => console.log('write', error.code));
  },
  (next) => { events(fs.createWriteStream(path.join(dir, 'no', 'such')), 'missing', next).write('x'); },
  (next) => {
    const stream = events(fs.createWriteStream(file, { autoClose: false, encoding: 'hex' }), 'kept');
    stream.write('6869');
    stream.close(() => { console.log('closed', text(), stream.fd, stream.closed); next(); });
  },
  (next) => {
    const stream = events(fs.createWriteStream(file, { flush: true, mode: 0o600 }), 'flushed', () => {
      console.log((fs.statSync(file).mode & 0o777).toString(8), text()); next();
    });
    stream.cork();
    for (const part of ['a', 'b', 'c']) stream.write(part);
    stream.uncork();
    stream.end();
  },
  (next) => {
    const calls = [];
    const own = {
      open: fs.open,
      write(fd, buffer, offset, length, position, done) { calls.push(`write ${buffer} ${offset} ${length} ${position}`); fs.write(fd, buffer, offset, Math.min(2, length), position, done); },
      close(fd, done) { calls.push('close'); fs.close(fd, done); },
    };
    const callbacks = { read: fs.read, write: fs.write };
    console.log('fs callbacks', own.open === fs.open, callbacks.read === fs.read, callbacks.write === fs.write);
    const stream = events(fs.createWriteStream(file, { fs: own, start: 0 }), 'own fs', () => { console.log(calls, text()); next(); });
    stream.write('abcde');
    stream.end('fg');
  },
  (next) => {
    for (const options of [{ flush: 'yes' }, { fs: { open() {} } }, { fs: { open() {}, write: 1 } }, { start: 'a' }, { start: -3 }]) {
      try {
        fs.createWriteStream(file, options);
        console.log('no error');
      } catch (error) {
        console.log(error.name, error.code, error.message);
      }
    }
    next();
  },
  (next) => {
    const buffer = Buffer.alloc(8, '.');
    fs.writeFileSync(file, '0123456789');
    const fd = fs.openSync(file, 'r+');
    fs.read(fd, buffer, 1, 3, 4, (error, count, same) => {
      console.log(error, count, String(buffer), same === buffer);
      fs.read(fd, { buffer, position: 0, length: 2 }, (error, count) => {
        console.log(error, count, String(buffer));
        console.log(fs.writeSync(fd, 'zz', 2), fs.writeSync(fd, Buffer.from('ABCDEF'), 2, 3, 6));
        const vectors = [Buffer.from('<'), Buffer.from('>')];
        fs.writev(fd, vectors, 0, (error, count, same) => {
          console.log(error, count, text(), same === vectors);
          fs.closeSync(fd);
          next();
        });
      });
    });
  },
  (next) => {
    const order = [];
    fs.stat(file, () => { order.push('stat'); setImmediate(() => { order.push('immediate in callback'); console.log(order.join(', ')); next(); }); setTimeout(() => {}, 0); });
    process.nextTick(() => order.push('tick'));
    Promise.resolve().then(() => order.push('microtask')).then(() => order.push('second'));
    fs.promises.readFile(file).then(() => {});
  },
  () => { fs.rmSync(dir, { recursive: true }); console.log('done'); },
];
let index = 0;
const next = () => { const step = steps[index++]; if (step) step(next); };
next();
