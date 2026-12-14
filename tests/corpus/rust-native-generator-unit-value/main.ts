// @rust-only
// @no-engine
function* steps(): Generator<void, string, unknown> {
    yield undefined;
    return 'done';
}
const it = steps();
console.log(JSON.stringify(it.next()));
console.log(JSON.stringify(it.next()));
