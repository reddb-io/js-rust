/// <reference types="node" />
import { spawn } from "node:child_process";

async function main(): Promise<void> {
  const child = spawn("node", ["-e", "process.stdin.pipe(process.stdout)"], {
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  });
  let events = "";
  let data = "";
  const closed = new Promise<void>((resolve, reject) => {
    child.on("error", reject);
    child.on("spawn", () => { events += "spawn "; });
    child.once("spawn", () => { events += "second "; });
    child.once("close", () => { events += "close"; resolve(); });
    child.stdin?.on("error", reject);
    child.stdout?.on("error", reject);
    child.stderr?.once("error", reject);
    child.stdout?.on("data", (chunk) => { data += chunk.toString(); });
    child.stdout?.on("end", () => { events += "end "; });
  });
  console.log("identity", child.stdin === child.stdin, child.stdout === child.stdout,
    child.stderr === child.stderr, child.stdout === child.stderr);
  console.log("present", !!child?.stdin, child?.pid !== undefined);
  child.stdin.write("hello");
  child.stdin.end();
  await closed;
  console.log("received", data, events);

  const quiet = spawn("node", ["-e", ""], { stdio: "ignore", windowsHide: true });
  quiet.stdin?.on("error", () => { console.log("unexpected"); });
  quiet.stdout?.on("data", () => { console.log("unexpected"); });
  await new Promise<void>((resolve) => quiet.once("close", () => resolve()));
  console.log("absent", quiet.stdin === null, quiet.stdout === null, quiet.stderr === null);
}

void main();
