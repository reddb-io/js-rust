// @rust-only
// @no-engine
async function main() {
    const badUrl = fetch('invalid');
    console.log('returned');
    try { await badUrl; } catch (error) { console.log('url', error instanceof TypeError); }

    const source = new Request('https://example.test/', { method: 'POST', body: 'data' });
    const badMethod = fetch(source, { method: 'GET' });
    console.log('retained', source.bodyUsed);
    try { await badMethod; } catch (error) { console.log('method', error instanceof TypeError); }
    console.log(await source.text(), source.bodyUsed);

    const consumed = fetch(source);
    console.log('pending');
    try { await consumed; } catch (error) { console.log('body', error instanceof TypeError); }
}
main();
