// @rust-only
// @no-engine
const a = /ab/;
const b = /ab/;
a.note = "one";
console.log(a.note, b.note, Object.hasOwn(a, "note"));
console.log(delete a.note, a.note);
function make(global) {
  return new RegExp("a", global ? "g" : undefined);
}
console.log(make(true).flags, make(false).flags);
console.log("a".concat("-", 3, true));
function transform(pattern) {
  return "abc".replace(pattern, function(match) { return match.toUpperCase(); });
}
console.log(transform("a"), transform(/b/));
console.log("abc".search(/b/), "abc".search("z"));
