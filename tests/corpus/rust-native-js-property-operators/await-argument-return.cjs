const toHex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
function describe(value, suffix) {
  return `[${value}]${suffix ?? ""}`;
}
const count = (value) => value.length;

class Signer {
  constructor() {
    this.digest = async () => new Uint8Array([1, 2, 255]);
  }
  async sign() {
    return toHex(await this.digest());
  }
  async describe() {
    return describe(await this.digest());
  }
  async count() {
    return count(await this.digest());
  }
}

async function main() {
  const signer = new Signer();
  console.log(await signer.sign());
  console.log(await signer.describe());
  console.log(await signer.count());
}
main();
