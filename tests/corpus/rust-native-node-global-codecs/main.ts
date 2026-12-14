// @rust-only
// @no-engine
const encoder = new TextEncoder()
const decoder = new TextDecoder()
console.log(decoder.decode(encoder.encode("Olá, café")))
console.log(encoder.encode("café").length)
