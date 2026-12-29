// @ts-nocheck
// Options that are not literals, out of range or spread are checked when the
// function runs, as in Node.
import { deflateSync, inflateSync } from 'node:zlib';

const bytes = new Uint8Array([1, 1, 1, 1, 2, 3]);
const attempt = (name, run) => {
  try {
    console.log(name, run().toString('hex'));
  } catch (error) {
    console.log(name, error.name, error.code, error.message);
  }
};
const level = 1;
attempt('variable level', () => inflateSync(deflateSync(bytes, { level })));
attempt('level out of range', () => deflateSync(bytes, { level: 10 }));
attempt('strategy', () => inflateSync(deflateSync(bytes, { level: 1, strategy: 1 })));
attempt('finish flush', () => inflateSync(deflateSync(bytes), { finishFlush: 2 }));
attempt('incomplete', () => inflateSync(deflateSync(bytes).subarray(0, 5)));
attempt('incomplete with flush', () => inflateSync(deflateSync(bytes).subarray(0, 5), { finishFlush: 2 }));
attempt('spread', () => inflateSync(deflateSync(bytes, ...[{}])));
