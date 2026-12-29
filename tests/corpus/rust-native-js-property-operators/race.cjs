// @rust-only
// @no-engine
function first(value) {
  return Promise.race([value, Promise.resolve(8)]);
}
first(7).then(value => console.log("plain", value));
first(Promise.resolve(9)).then(value => console.log("promise", value));
