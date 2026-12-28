'use strict';
// ssh2-sftp-client uploads with `fs.createReadStream(lPath, opts.readStreamOptions)`.
// `rust-native-fs-streams` covers the options themselves.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const file = path.join(os.tmpdir(), `js-rust-read-stream-${process.pid}.txt`);
fs.writeFileSync(file, 'alpha beta gamma');
async function readAll() {
  let text = '';
  for await (const chunk of fs.createReadStream(file)) {
    text += chunk.toString();
  }
  return text;
}
// Read buffers stay Buffers through erased values (utf8 toString, isBuffer).
const erased = [fs.readFileSync(file)][0];
console.log('sync', erased.toString(), Buffer.isBuffer(erased));
readAll().then((text) => {
  console.log('read', text.length, text.split(' ')[1]);
  fs.unlinkSync(file);
});
