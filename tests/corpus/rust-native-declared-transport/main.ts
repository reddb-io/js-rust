import { Client, Pipe } from "./sdk.js";
import type { Transport } from "./sdk.js";

async function main(): Promise<void> {
  const client = new Client();
  const pipe = new Pipe();
  await client.connect(pipe);
  console.log("same", client.transport() === pipe);
  await pipe.close();

  const literal: Transport = {
    async start() { this.onmessage?.("literal"); },
    async close() { this.onmessage?.("done"); },
    setVersion(version) { console.log("version", version); },
  };
  await client.connect(literal);
  console.log("same", client.transport() === literal);
  await literal.close();
}
main();
