'use strict';
// Synchronous use of a zlib stream, as packages do through `_processChunk`,
// one-shot functions with options, and subclasses.
const zlib = require('zlib');
const { constants } = zlib;

const text = 'abcdefghij'.repeat(5000);

function processSync() {
  const gzip = new zlib.Gzip({ level: 6 });
  gzip.on('error', (error) => console.log('unexpected', error.message));
  const packed = gzip._processChunk(Buffer.from(text), constants.Z_FINISH);
  console.log(Buffer.isBuffer(packed), packed.length, gzip.bytesWritten, gzip._handle);

  // minizlib keeps the handle over several synchronous calls.
  const Kind = 'Gunzip';
  const gunzip = new zlib[Kind]({ chunkSize: 1024 });
  const pieces = [];
  for (let at = 0; at < packed.length; at += 40) {
    const handle = gunzip._handle;
    const nativeClose = handle.close;
    handle.close = () => {};
    const ownClose = gunzip.close;
    gunzip.close = () => {};
    const last = at + 40 >= packed.length;
    pieces.push(gunzip._processChunk(packed.subarray(at, at + 40), last ? constants.Z_FINISH : constants.Z_NO_FLUSH));
    gunzip._handle = handle;
    handle.close = nativeClose;
    gunzip.close = ownClose;
    gunzip.removeAllListeners('error');
  }
  console.log(Buffer.concat(pieces).toString() === text, gunzip._handle.close === gunzip._handle.close);
  gunzip.close();
  console.log(gunzip._handle);

  const inflate = new zlib.Inflate();
  try {
    inflate._processChunk(Buffer.from('nonsense'), constants.Z_FINISH);
  } catch (error) {
    console.log(error.message, error.code, error.errno);
  }
  const tiny = new zlib.Inflate({ maxOutputLength: 100 });
  try {
    tiny._processChunk(zlib.deflateSync(text), constants.Z_FINISH);
  } catch (error) {
    console.log(error.name, error.message, error.code);
  }
}

function oneShot() {
  const dictionary = Buffer.from('abcdefghij');
  const packed = zlib.deflateSync(text, { dictionary, level: 9 });
  console.log(zlib.inflateSync(packed, { dictionary }).toString() === text);
  console.log(zlib.gunzipSync(zlib.gzipSync(text, { level: 1, windowBits: 10 })).length);
  console.log(zlib.inflateRawSync(zlib.deflateRawSync(text, { windowBits: 8 })).length);
  console.log(zlib.unzipSync(zlib.gzipSync('x')).toString(), zlib.unzipSync(zlib.deflateSync('y')).toString());
  console.log(zlib.gunzipSync(Buffer.concat([zlib.gzipSync('one '), zlib.gzipSync('two')])).toString());
  for (const attempt of [
    () => zlib.gunzipSync(zlib.gzipSync(text), { maxOutputLength: 10 }),
    () => zlib.gunzipSync(Buffer.from('nope')),
    () => zlib.inflateSync(zlib.deflateSync(text).subarray(0, 10)),
    () => zlib.inflateSync(packed),
    () => zlib.gzipSync(text, { level: 42 }),
    () => zlib.gzipSync({}),
  ]) {
    try {
      attempt();
      console.log('passed');
    } catch (error) {
      console.log(error.name, error.code, error.message);
    }
  }
  const partial = zlib.gzipSync('partial content').subarray(0, 24);
  console.log(zlib.gunzipSync(partial, { finishFlush: constants.Z_SYNC_FLUSH }).toString());
}

class Counting extends zlib.Gunzip {
  constructor(options) {
    super(options);
    this.seen = 0;
  }
  _transform(chunk, encoding, callback) {
    this.seen += chunk.length;
    super._transform(chunk, encoding, callback);
  }
}

function subclass() {
  const counting = new Counting({ chunkSize: 256 });
  let size = 0;
  counting.on('data', (chunk) => { size += chunk.length; });
  counting.on('end', () => console.log('counted', counting.seen > 0, size, counting.bytesWritten > 0, counting instanceof zlib.Gunzip));
  counting.end(zlib.gzipSync(text));
}

function asynchronous() {
  zlib.gzip(text, (error, packed) => {
    console.log('gzip', error, packed.length > 0);
    zlib.gunzip(packed, { chunkSize: 128 }, (failure, plain) => {
      console.log('gunzip', failure, plain.toString() === text);
      zlib.inflate(packed, (wrong) => {
        console.log(wrong.message, wrong.code);
        subclass();
      });
    });
  });
  try {
    zlib.gzip('x');
  } catch (error) {
    console.log(error.code, error.message);
  }
}

processSync();
oneShot();
asynchronous();
