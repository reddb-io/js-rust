class Crc32Js {
  digestLength = 4;
  checksum = 0;
  update(data) {
    for (let i = 0; i < data.length; ++i) this.checksum += data[i];
  }
  digestSync() {
    return this.checksum;
  }
}
const nativeSum = process.versions.node ? (data, start) => { let total = start; for (const byte of data) total += byte; return total; } : undefined;
const Crc32Node = nativeSum ? buildNativeClass(nativeSum) : Crc32Js;
function buildNativeClass(sum) {
  return class Crc32Node {
    digestLength = 4;
    value = 0;
    update(data) {
      this.value = sum(data, this.value);
    }
    digestSync() {
      return this.value;
    }
  };
}

function encode(Crc32, bytes) {
  const checksum = new Crc32();
  checksum.update(bytes);
  return checksum.digestSync();
}

const out = new Uint8Array([1, 2, 3, 4]);
const checksum = new Crc32Node();
checksum.update(out.subarray(0, 2));
console.log(checksum.digestSync(), checksum.digestLength);
checksum.update(out.subarray(2));
console.log(checksum.digestSync());
console.log(encode(Crc32Node, out), encode(Crc32Js, out));
