'use strict';
// The zlib streams: every codec, options, flush, params, errors and events.
const zlib = require('zlib');
const { Readable, Writable, pipeline } = require('stream');
const { promisify } = require('util');
const run = promisify(pipeline);

function collect() {
  const chunks = [];
  const sink = new Writable({
    write(chunk, _, done) {
      chunks.push(chunk);
      done();
    },
  });
  sink.result = () => Buffer.concat(chunks);
  return sink;
}
const text = 'the quick brown fox jumps over the lazy dog. '.repeat(400);

async function pairs() {
  for (const [name, encode, decode] of [
    ['gzip', zlib.createGzip, zlib.createGunzip],
    ['deflate', zlib.createDeflate, zlib.createInflate],
    ['raw', zlib.createDeflateRaw, zlib.createInflateRaw],
    ['unzip gzip', zlib.createGzip, zlib.createUnzip],
    ['unzip deflate', zlib.createDeflate, zlib.createUnzip],
  ]) {
    const packed = collect();
    const encoder = encode();
    await run(Readable.from([text.slice(0, 1000), text.slice(1000)]), encoder, packed);
    const plain = collect();
    const decoder = decode({ chunkSize: 64 });
    await run(Readable.from([packed.result()]), decoder, plain);
    console.log(name, packed.result().length, plain.result().toString() === text,
      encoder.bytesWritten, decoder.bytesWritten, encoder.constructor.name, decoder.constructor.name);
  }
}

async function options() {
  const dictionary = Buffer.from('the quick brown fox');
  const packed = collect();
  await run(Readable.from([text]), zlib.createDeflate({ dictionary, level: 9, memLevel: 9 }), packed);
  const plain = collect();
  await run(Readable.from([packed.result()]), zlib.createInflate({ dictionary }), plain);
  console.log('dictionary', plain.result().toString() === text);
  for (const wrong of [undefined, { dictionary: Buffer.from('other') }]) {
    try {
      await run(Readable.from([packed.result()]), zlib.createInflate(wrong), collect());
    } catch (error) {
      console.log(error.name, error.message, error.code, error.errno);
    }
  }
  for (const bad of [
    { level: 10 }, { level: 'a' }, { chunkSize: 10 }, { windowBits: 20 }, { memLevel: 0 }, { strategy: 9 },
    { flush: 7 }, { finishFlush: -1 }, { dictionary: 'x' }, { chunkSize: Infinity }, { maxOutputLength: 0 },
  ]) {
    try {
      zlib.createGzip(bad);
      console.log('accepted', bad);
    } catch (error) {
      console.log(error.name, error.code, error.message);
    }
  }
}

function flushing() {
  return new Promise((resolve) => {
    const deflate = zlib.createDeflateRaw({ level: 1 });
    const inflate = zlib.createInflateRaw();
    const seen = [];
    deflate.on('data', (chunk) => inflate.write(chunk));
    inflate.on('data', (chunk) => {
      seen.push(chunk.toString());
      console.log('received', JSON.stringify(seen.join('')));
    });
    deflate.write('first');
    deflate.flush(() => {
      console.log('flushed', seen.length >= 0);
      deflate.params(9, zlib.constants.Z_DEFAULT_STRATEGY, () => {
        console.log('params', deflate._level, deflate._strategy);
        deflate.write(' second');
        deflate.flush(zlib.constants.Z_SYNC_FLUSH, () => {
          deflate.end(' third');
          deflate.on('end', () => {
            inflate.end();
            inflate.on('close', () => {
              console.log('closed', inflate.destroyed, inflate._closed, seen.join(''));
              resolve();
            });
          });
        });
      });
    });
  });
}

function failures() {
  const cases = [
    ['not gzip', zlib.createGunzip(), Buffer.from('plain text')],
    ['truncated', zlib.createGunzip(), zlib.gzipSync(text).subarray(0, 50)],
    ['tolerated', zlib.createGunzip({ finishFlush: zlib.constants.Z_SYNC_FLUSH }), zlib.gzipSync('short').subarray(0, 20)],
    ['trailing', zlib.createGunzip(), Buffer.concat([zlib.gzipSync('a'), zlib.gzipSync('b'), Buffer.alloc(4)])],
    ['garbage', zlib.createGunzip(), Buffer.concat([zlib.gzipSync('a'), Buffer.from([1, 2, 3])])],
    ['ended', zlib.createInflate(), Buffer.concat([zlib.deflateSync('a'), Buffer.from('more')])],
    ['rejected', zlib.createInflate({ rejectGarbageAfterEnd: true }), Buffer.concat([zlib.deflateSync('a'), Buffer.from('more')])],
  ];
  return cases.reduce((before, [name, stream, input]) => before.then(() => new Promise((resolve) => {
    const chunks = [];
    stream.on('data', (chunk) => chunks.push(chunk));
    stream.on('error', (error) => console.log(name, 'error', error.message, error.code, error.errno, Object.keys(error)));
    stream.on('end', () => console.log(name, 'end', Buffer.concat(chunks).toString()));
    stream.on('close', () => {
      console.log(name, 'close', stream._handle);
      resolve();
    });
    stream.end(input);
  })), Promise.resolve());
}

function reflection() {
  const gzip = new zlib.Gzip({ level: 3 });
  console.log(gzip instanceof zlib.Gzip, gzip instanceof zlib.Gunzip, gzip instanceof require('stream').Transform);
  console.log(gzip._level, gzip._chunkSize, gzip._mode, gzip._defaultFlushFlag, gzip._finishFlushFlag, gzip._outOffset);
  console.log(gzip._outBuffer.length, gzip._handle.constructor.name, typeof gzip._handle.onerror, gzip._closed);
  gzip.reset();
  gzip.close(() => console.log('closed gzip', gzip._closed));
  console.log(gzip._handle);
  try {
    gzip.reset();
  } catch (error) {
    console.log(error.code, error.message.split('\n')[0]);
  }
  console.log(typeof zlib.Zlib, typeof zlib.Deflate, zlib.createGzip.name, zlib.createGzip.length);
}

(async () => {
  await pairs();
  await options();
  await flushing();
  await failures();
  reflection();
})();
