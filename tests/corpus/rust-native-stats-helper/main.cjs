const fs = require("node:fs");

function read(snapshot) {
  const mode = snapshot.mode;
  const uid = snapshot.uid;
  const gid = snapshot.gid;
  return snapshot.isFile() && mode > 0 && uid >= 0 && gid >= 0;
}

function inspectFile(path) {
  return read(fs.statSync(path));
}

console.log("file", inspectFile(__filename));
console.log("directory", inspectFile(__dirname));
const user = process.getuid && process.getuid();
const group = process.getgid && process.getgid();
console.log("ids", typeof user, typeof group);
