// @rust-only
// @no-engine
const stream = require("stream")
const { Readable, Writable, Duplex, Transform } = require("node:stream")
class Source extends stream.Readable {}
class Sink extends stream.Writable {}
class Pair extends stream.Duplex {}
class Filter extends stream.Transform {}
console.log(Object.getPrototypeOf(Source) === Readable, Object.getPrototypeOf(Sink) === Writable)
console.log(Object.getPrototypeOf(Pair) === Duplex, Object.getPrototypeOf(Filter) === Transform)
console.log(stream.Readable === Readable, stream.Writable === Writable)
