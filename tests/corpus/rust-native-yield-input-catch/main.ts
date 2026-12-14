// @rust-only
// @no-engine
function* deliver(): Generator<string, string, boolean> {
    let result: any = false;
    try {
        result = yield 'ready';
        console.log('input', result);
    } catch {
        return 'failed';
    }
    return result ? 'yes' : 'no';
}
const gen = deliver();
console.log(JSON.stringify(gen.next()));
console.log(JSON.stringify(gen.next(true)));
const broken = deliver();
console.log(JSON.stringify(broken.next()));
console.log(JSON.stringify(broken.throw(new Error('bad'))));
