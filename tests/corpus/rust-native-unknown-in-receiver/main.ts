import { readdirSync } from "node:fs";

function isMissing(error: unknown): boolean {
  return typeof error === "object" && error !== null && "code" in error && error.code === "ENOENT";
}

try {
  readdirSync("./missing-directory");
} catch (error) {
  console.log("fs", isMissing(error));
}
console.log("record", isMissing({ code: "ENOENT" }), isMissing({ code: "EACCES" }));
console.log("absent", isMissing({}), isMissing(null), isMissing("ENOENT"));
