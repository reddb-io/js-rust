import { execFileSync } from "node:child_process";

const child = process.env.JS_RUST_EXEC_FILE_HELPER!;
const args = ["bytes"];
const output = execFileSync(child, args, { stdio: "pipe", timeout: 60000 });
console.log(Buffer.isBuffer(output), output.length, output[0], output[1], output[2]);
const explicit = execFileSync(child, args, { encoding: "buffer" });
console.log(Buffer.isBuffer(explicit), explicit[1]);
console.log(execFileSync(child, ["ok"], { encoding: "utf8", stdio: "pipe" }).trim());
try {
  execFileSync(child, ["fail"], {
    stdio: "pipe",
    timeout: 60000,
  });
} catch (error) {
  const failure: any = error;
  console.log(failure.status, Buffer.isBuffer(failure.stdout), Buffer.isBuffer(failure.stderr));
  console.log(failure.stdout[0], failure.stderr[0]);
}
