// @rust-only
// @no-engine
function* relay(): Generator<number, number, number> {
    let answer = 0;
    answer = yield 7;
    console.log('resumed', answer);
    return yield answer + 2;
}
const gen = relay();
console.log(JSON.stringify(gen.next()));
console.log(JSON.stringify(gen.next(11)));
console.log(JSON.stringify(gen.next(23)));
