// @rust-only
// @no-engine
async function* count(): AsyncGenerator<number, void, unknown> {
    try { yield 1; yield 2; }
    finally { console.log('finally'); }
}
async function main() {
    const iterator: AsyncIterator<number> = count();
    console.log('errors' in iterator, 'next' in iterator, 'return' in iterator, 'throw' in iterator);
    console.log(typeof iterator.next, typeof iterator.return, typeof iterator.throw);
    console.log(JSON.stringify(await iterator.next()));
    console.log(JSON.stringify(await iterator.return?.()));
    console.log(JSON.stringify(await iterator.next()));
}
main();
