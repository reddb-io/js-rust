"use strict";
// Stream classes extended with `class`, their events, state and errors.
const { Readable, Writable, Duplex, Transform, PassThrough } = require("stream");
const say = (...parts) => console.log(...parts);
class Counter extends Readable {
  constructor(limit, options) { super(options); this.limit = limit; this.index = 0; }
  _read(size) {
    if (this.index === 0) say("first read", size);
    this.index += 1;
    this.push(this.index > this.limit ? null : String(this.index));
  }
}
const counter = new Counter(5);
counter.setEncoding("utf8");
let text = "";
counter.on("data", (chunk) => { text += chunk; });
counter.on("end", () => say("counter end", text, counter.readableEnded, counter.destroyed));
counter.on("close", () => say("counter close", counter.destroyed, counter.closed));

class Upper extends Transform {
  _transform(chunk, encoding, callback) { say("transform", encoding, chunk.toString()); callback(null, chunk.toString().toUpperCase()); }
  _flush(callback) { this.push("!"); callback(); }
}
const upper = new Upper();
const collected = [];
const sink = new Writable({
  write(chunk, encoding, callback) { collected.push(chunk.toString()); setImmediate(callback); },
  final(callback) { say("final"); callback(); },
});
upper.pipe(sink).on("finish", () => say("sink finish", collected.join("|"), sink.writableFinished));
sink.on("pipe", (source) => say("late pipe listener", source === upper));
sink.on("unpipe", (source) => say("unpipe", source === upper));
upper.write("a"); upper.write("b"); upper.end("c");

const objects = new PassThrough({ objectMode: true, highWaterMark: 2 });
say("write results", objects.write({ a: 1 }), objects.write({ b: 2 }), objects.write({ c: 3 }));
objects.on("drain", () => say("drain"));
objects.on("data", (value) => say("object", JSON.stringify(value)));
objects.end();
objects.on("end", () => say("objects end"));

const duplex = new Duplex({
  read() { this.push("read"); this.push(null); },
  write(chunk, encoding, callback) { say("duplex write", chunk.toString()); callback(); },
});
duplex.on("readable", () => { let chunk; while ((chunk = duplex.read()) !== null) say("duplex readable", chunk.toString()); });
duplex.on("end", () => say("duplex end"));
duplex.on("finish", () => say("duplex finish"));
duplex.end("x");
say(duplex instanceof Readable, duplex instanceof Writable, counter instanceof Writable, sink instanceof Writable, upper instanceof Duplex);
say(upper.readableHighWaterMark, upper.writableHighWaterMark, objects.readableObjectMode, objects.writableObjectMode, objects.readableHighWaterMark);
