// @ts-nocheck
function read() {
  try {
    const fs = require("node:fs") as typeof import("node:fs");
    console.log("loaded", typeof fs.readFileSync);
  } catch (error) {
    console.log(error.name, error.message);
  } finally {
    console.log("finished");
  }
}
function shadow(require: (s: string) => string) {
  const result = require("local");
  console.log(result);
}
read();
shadow((s: string) => s + " binding");
