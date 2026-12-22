// @rust-only
// @no-engine
function record(state, key) {
    state.seen ?? (state.seen = new WeakSet());
    const seen = state.seen;
    console.log(seen.has(key), seen.add(key) === seen, seen.has(key));
    console.log(seen.delete(key), seen.has(key), seen.delete(key));
}
record({}, {});
