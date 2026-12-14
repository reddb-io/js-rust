import { spawn } from "node:child_process";

async function main(): Promise<void> {
  const child = spawn("node", ["-e", "process.stdin.resume()"], {
    stdio: ["pipe", "ignore", "inherit"],
    windowsHide: true,
  });
  const closed = new Promise<void>((resolve) => {
    child.once("close", () => resolve());
  });
  console.log("write", child.stdin.write("hello\n"));
  const chunk = "hello\n".repeat(200000);
  await new Promise<void>((resolve) => {
    if (child.stdin.write(chunk)) {
      resolve();
    } else {
      child.stdin.once("drain", resolve);
    }
  });
  child.stdin.end();
  await closed;
  console.log("done");
}

void main();
