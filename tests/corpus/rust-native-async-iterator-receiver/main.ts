// @rust-only
// @no-engine
async function* values(): AsyncGenerator<number, void, unknown> {
    yield 5;
    yield 6;
}
async function main() {
    const source: AsyncIterable<number> = values();
    const it: AsyncIterator<number> = source[Symbol.asyncIterator]();
    console.log(it === source[Symbol.asyncIterator]());
    console.log(JSON.stringify(await it.next()));
    console.log(JSON.stringify(await source[Symbol.asyncIterator]().next()));
    console.log(JSON.stringify(await it.next()));
}
main();
