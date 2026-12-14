// @rust-only
// @no-engine
function local(process) {
  return process.argv[2];
}
console.log(process.argv[2], process.argv[3], process.argv[4]);
console.log(local({ argv: [0, 1, "local"] }));
