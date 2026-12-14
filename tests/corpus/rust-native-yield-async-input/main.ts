// @rust-only
// @no-engine
async function* sequence(): AsyncGenerator<number, number, number> {
    const first = yield await Promise.resolve(4);
    return yield first + 1;
}
async function main() {
    const it = sequence();
    console.log(JSON.stringify(await it.next()));
    console.log(JSON.stringify(await it.next(8)));
    console.log(JSON.stringify(await it.next(10)));
}
main();
