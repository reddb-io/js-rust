// @rust-only
// @no-engine
function target(): any {
    console.log('target');
    return { send(value: number) { console.log('send', value); return value > 0; } };
}
function* exchange(): Generator<number, number, number> {
    target().send(yield 1);
    if (target().send(yield 2)) return 3;
    return 4;
}
const gen = exchange();
console.log(JSON.stringify(gen.next()));
console.log(JSON.stringify(gen.next(10)));
console.log(JSON.stringify(gen.next(20)));
