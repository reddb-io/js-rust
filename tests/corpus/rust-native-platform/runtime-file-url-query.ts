import { pathToFileURL } from "node:url";

let calls = 0;
function timestamp(): number {
  calls += 1;
  return Date.now();
}

async function load(path: string): Promise<unknown> {
  const fileUrl = pathToFileURL(path).href;
  return import(`${fileUrl}?t=${timestamp()}`);
}

async function main(): Promise<void> {
  try {
    await load("js-rust-no-such-file.mjs");
  } catch (error) {
    console.log((error as NodeJS.ErrnoException).code, calls);
  }
}

void main();
