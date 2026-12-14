// @rust-only
// @no-engine
async function* done(): AsyncGenerator<void, number, unknown> {
    await Promise.resolve();
    return 12;
}
async function main() {
    const source = done();
    console.log(JSON.stringify(await source.next()));
    console.log(JSON.stringify(await source.next()));
}
main();
