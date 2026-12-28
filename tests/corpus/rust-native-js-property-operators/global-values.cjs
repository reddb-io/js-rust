"use strict";

// The global object exposes Web Crypto, base64 helpers and process versions
// through optional chains, aliases and computed reads.
const direct = globalThis?.crypto;
console.log(typeof direct, typeof direct?.getRandomValues, typeof direct?.randomUUID);

const bare = crypto;
console.log(bare === globalThis.crypto, typeof bare.subtle);
const bytes = bare.getRandomValues(new Uint8Array(8));
console.log(bytes.length, bare.randomUUID().length);

function read(name) {
  return globalThis[name];
}
console.log(typeof read("crypto"), "crypto" in globalThis);
console.log(read("btoa")("native"), read("atob")(read("btoa")("native")));

const host = globalThis?.process;
console.log(typeof host?.versions?.node, host.versions.node === process.versions.node);
