// @rust-only
// @no-engine
import * as fs from "node:fs";
import { fileURLToPath } from "node:url";

const filename = fileURLToPath(import.meta.url);
const stats = fs.statSync(filename);
// One cached Date per member: identity and mutation survive.
const modified = stats.mtime;
console.log("identity", stats.mtime === modified, stats.atime === stats.atime, stats.mtime === stats.atime);
console.log("value", modified.getTime() === Math.round(stats.mtimeMs), stats.atime.valueOf() === Math.round(stats.atimeMs));
function positive(date: Date): boolean {
  return date.getTime() > 0;
}
console.log("passed", positive(stats.mtime));
modified.setTime(0);
console.log("mutated", stats.mtime.getTime(), stats.mtimeMs > 0);
const other = fs.statSync(filename);
console.log("fresh", other.mtime.getTime() > 0, other.mtime !== modified);
