"use strict";
// `stream/promises` and `stream/consumers`.
const stream = require("stream");
const { Readable, Writable, PassThrough, Transform, pipeline } = stream;
const { promisify } = require("util");
const promises = require("stream/promises");
const consumers = require("stream/consumers");
const run = (...stages) => new Promise((resolve) => {
  const result = pipeline(...stages, (error, value) => { console.log("callback", error ? error.code || error.message : error, value); resolve(); });
  console.log("returns", result === stages[stages.length - 1], result instanceof PassThrough);
});
async function main() {
  const text = [];
  const target = () => new Writable({ write(chunk, encoding, callback) { text.push(chunk.toString()); callback(); } });
  await run(Readable.from(["x", "y"]), new PassThrough(), target());
  console.log(text.join(""));
  await run(["1", "2", "3"], target());
  await run(async function* () { yield "g1"; yield "g2"; }, async function* (source) { for await (const part of source) yield String(part).toUpperCase(); }, target());
  console.log(text.join(""));
  const bad = new Writable({ write(chunk, encoding, callback) { callback(new Error("no space")); } });
  const source = Readable.from(["x", "y"]);
  await run(source, bad);
  console.log("destroyed", source.destroyed, bad.destroyed);
  await run(Readable.from(["a", "b"]), async (parts) => { let all = ""; for await (const part of parts) all += part; return all; });
  const slow = new Writable({ highWaterMark: 1, write(chunk, encoding, callback) { text.push("slow" + chunk); setTimeout(callback, 1); } });
  await run(function* () { yield "a"; yield "b"; yield "c"; }, slow);
  console.log(text.slice(-3).join());
  await run(async function* () { yield "a"; throw new Error("source failed"); }, target());
  await promises.pipeline(Readable.from(["p"]), target());
  console.log(await promises.pipeline(Readable.from(["p", "q"]), async (parts) => { const all = []; for await (const part of parts) all.push(part); return all.length; }));
  try { await promises.pipeline(Readable.from(["p"]), new Transform({ transform(chunk, encoding, callback) { callback(new Error("bad transform")); } }), target()); } catch (error) { console.log("rejected", error.message); }
  const controller = new AbortController();
  const stuck = promises.pipeline(new Readable({ read() {} }), target(), { signal: controller.signal });
  controller.abort();
  try { await stuck; } catch (error) { console.log(error.name, error.code); }
  await promisify(pipeline)(Readable.from(["z"]), target());
  console.log(text[text.length - 1]);
  const through = new PassThrough();
  setTimeout(() => through.end("late"), 1);
  through.resume();
  await promises.finished(through);
  console.log("finished", through.destroyed);
  await promisify(stream.finished)(Readable.from([]).resume());
  console.log(await consumers.text(Readable.from(["a", Buffer.from("b"), "c"])));
  console.log(await consumers.json(Readable.from(['{"a":', "[1,2]}"])));
  console.log((await consumers.buffer(Readable.from([Buffer.from("xy"), Buffer.from("z")]))).toString());
  console.log(stream.isReadable(through), stream.isErrored(bad), stream.isDisturbed(source), stream.isReadable({}));
  try { pipeline(Readable.from([]), target()); } catch (error) { console.log(error.code, error.message); }
  try { pipeline(() => {}); } catch (error) { console.log(error.code, error.message); }
  console.log(stream.getDefaultHighWaterMark(false), stream.getDefaultHighWaterMark(true), typeof stream.promises.pipeline, pipeline.name, stream.finished.name);
}
main().then(() => console.log("end"), (error) => console.log("failed", error));
