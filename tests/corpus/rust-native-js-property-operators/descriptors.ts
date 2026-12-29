// @rust-only
// @no-engine
/// <reference types="node" />
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";

const dir: string = fs.mkdtempSync(path.join(os.tmpdir(), "js-rust-descriptors-"));
const file: string = path.join(dir, "token");
fs.writeFileSync(file, "héllo token");
for (const read of [0, 1]) {
  const fd: number = fs.openSync(file, "r");
  console.log(read === 0 ? fs.readFileSync(fd, "latin1") : fs.readFileSync(fd, "hex"));
  fs.closeSync(fd);
}
fs.rmSync(dir, { recursive: true });
