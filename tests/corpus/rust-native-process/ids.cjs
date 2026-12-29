// @rust-only
// @no-engine
console.log(typeof process.geteuid, typeof process.getegid);
if (process.geteuid && process.getegid) {
    console.log(process.geteuid(), process.getegid());
}
