// @rust-only
// @no-engine
class Brand {
  static tag = "base";
  static [Symbol.hasInstance](value) {
    return value != null && value.kind === this.tag;
  }
}
class Other extends Brand { static tag = "other"; }
console.log({kind:"base"} instanceof Brand, {kind:"other"} instanceof Brand);
console.log({kind:"other"} instanceof Other, null instanceof Other);
