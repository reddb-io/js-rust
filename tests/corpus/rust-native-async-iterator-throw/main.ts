// @rust-only
// @no-engine
async function* run(): AsyncGenerator<string, void, unknown> {
    try { yield 'first'; }
    catch (error) { console.log('catch', error); yield 'recovered'; }
    finally { console.log('finally'); }
}
async function main() {
    const it: AsyncIterator<string> = run();
    console.log(JSON.stringify(await it.next()));
    console.log(JSON.stringify(await it.throw!('bad')));
    console.log(JSON.stringify(await it.next()));
}
main();
