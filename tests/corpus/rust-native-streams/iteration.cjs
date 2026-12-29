"use strict";
// `Readable.from`, async iteration, `finished` and `pipeline`.
const { Readable, Writable, PassThrough, finished, pipeline, Transform } = require("stream");
async function collect(source) { const parts = []; for await (const part of source) parts.push(part); return parts; }
async function main() {
  console.log(await collect(Readable.from(["a", "b", "c"])));
  console.log(await collect(Readable.from("whole")));
  console.log((await collect(Readable.from(Buffer.from("bytes")))).map((b) => b.toString()));
  async function* source() { try { yield 1; yield 2; yield 3; } finally { console.log("source closed"); } }
  console.log(await collect(Readable.from(source())));
  for await (const value of Readable.from(source())) { console.log("first", value); break; }
  const failing = new Readable({ read() { this.push("x"); this.destroy(new Error("broken")); } });
  try { for await (const chunk of failing) console.log("chunk", chunk.toString()); } catch (error) { console.log("caught", error.message); }
  const through = new PassThrough();
  through.end("done");
  await new Promise((resolve, reject) => {
    finished(through, (error) => { console.log("finished", error === undefined); resolve(); });
    through.resume();
  });
  const early = new PassThrough();
  await new Promise((resolve) => { finished(early, (error) => { console.log(error.code, error.message); resolve(); }); early.destroy(); });
  const text = [];
  const upper = new Transform({ transform(chunk, encoding, callback) { callback(null, String(chunk).toUpperCase()); } });
  await new Promise((resolve) => {
    Readable.from(["p", "i", "p", "e"]).pipe(upper).on("data", (chunk) => text.push(chunk.toString())).on("end", resolve);
  });
  console.log(text.join(""));
}
main().then(() => console.log("end"), (error) => console.log("failed", error));
