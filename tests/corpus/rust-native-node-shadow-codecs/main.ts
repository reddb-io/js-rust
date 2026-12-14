// @rust-only
// @no-engine
export {}
class TextEncoder {
  encode(text: string) { return "local:" + text }
}
class TextDecoder {
  decode(text: string) { return text.toUpperCase() }
}
console.log(new TextDecoder().decode(new TextEncoder().encode("hello")))
