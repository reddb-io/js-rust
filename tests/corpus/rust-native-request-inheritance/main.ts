// @rust-only
// @no-engine
async function main() {
    const original = new Request(new URL('https://example.test'), { method: 'post', body: 'olá' });
    const copy = new Request(original, { method: 'put' });
    console.log(original.bodyUsed, copy.bodyUsed, copy.url, copy.method);
    console.log(copy.headers.get('content-type'), await copy.text(), copy.bodyUsed);
    try { await original.text(); } catch (error) { console.log('moved', error instanceof TypeError); }
    const empty = new Request('http://localhost');
    const head = new Request(empty, { method: 'head' });
    console.log(empty.method, head.method, head.body === null, empty.bodyUsed);
}
main();
