"use strict";
// Streams extended with constructor functions and `util.inherits`.
const stream = require("stream");
const util = require("util");
function Lower(options) {
  if (!(this instanceof Lower)) return new Lower(options);
  stream.Transform.call(this, options);
  this.total = 0;
}
util.inherits(Lower, stream.Transform);
Lower.prototype._transform = function (chunk, encoding, callback) {
  this.total += chunk.length;
  callback(null, chunk.toString("latin1").toLowerCase());
};
const lower = new Lower();
const parts = [];
lower.on("data", (chunk) => parts.push(chunk));
lower.on("end", () => console.log("lower", Buffer.concat(parts).toString(), lower.total));
lower.write("ABC"); lower.end(Buffer.from("DEF"));
console.log(lower instanceof Lower, lower instanceof stream.Transform, lower instanceof stream.Readable, typeof lower.pipe);

const failing = new stream.Writable({ write(chunk, encoding, callback) { callback(new Error("disk full")); } });
failing.on("error", (error) => console.log("error", error.message, failing.destroyed, failing.errored === error));
failing.on("close", () => console.log("failing close"));
failing.write("x", (error) => console.log("write callback", error && error.message));

const ended = new stream.Writable({ write(chunk, encoding, callback) { callback(); } });
ended.on("error", (error) => console.log("ended", error.code, error.message));
ended.end("last", () => console.log("end callback"));
ended.write("more", (error) => console.log("late", error.code));

const destroyed = new stream.Readable({ read() {}, destroy(error, callback) { console.log("destroy hook", error && error.message); callback(error); } });
destroyed.on("error", (error) => console.log("destroyed error", error.message));
destroyed.on("close", () => console.log("destroyed close"));
destroyed.destroy(new Error("stop"));
destroyed.destroy(new Error("ignored"));

const bare = new stream.Readable();
bare.on("error", (error) => console.log("bare", error.code, error.message));
bare.resume();
try { new stream.Writable().write(null); } catch (error) { console.log(error.name, error.code, error.message); }
try { new stream.Writable({ write() {} }).write(5); } catch (error) { console.log(error.name, error.code, error.message); }

const corked = new stream.Writable({ writev(chunks, callback) { console.log("writev", chunks.map(({ chunk, encoding }) => chunk.toString() + ":" + encoding).join(",")); callback(); } });
corked.cork(); corked.write("a"); corked.write("b", "latin1"); corked.write(Buffer.from("c"));
console.log("corked", corked.writableCorked, corked.writableLength);
process.nextTick(() => corked.uncork());
corked.on("finish", () => console.log("corked finish"));
corked.end();
