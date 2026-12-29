// @rust-only
// @no-engine
// `number += erased` keeps JavaScript addition for non-string operands.
class Hash {
  bytesHashed = 0;
  update(data) {
    let { length } = data;
    this.bytesHashed += length;
    return this.bytesHashed;
  }
  add(value) {
    this.bytesHashed += value;
    return this.bytesHashed;
  }
}
const hash = new Hash();
console.log(hash.update([1, 2, 3]), hash.update("abcd"), hash.add(true), hash.add(null));
console.log(Number.isNaN(hash.add(undefined)));
