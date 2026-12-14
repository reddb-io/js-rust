// @rust-only
// @no-engine
async function main() {
    const headers = new Headers([['X-ID', ' api ']]);
    const init: ConstructorParameters<typeof Request>[1] = { method: 'post', headers };
    const bytes = new Uint8Array([104, 105]);
    init.body = bytes.buffer;
    const req = new Request('https://EXAMPLE.test:443/api', init);
    bytes[0] = 97;
    headers.set('x-id', 'source');
    const copy = req.clone();
    copy.headers.set('x-id', 'copy');
    console.log(req.url, req.method, req.headers.get('x-id'), copy.headers.get('x-id'));
    console.log(req !== copy, req instanceof Request, req.bodyUsed, await req.text(), req.bodyUsed);
    console.log(copy.bodyUsed, (await copy.arrayBuffer()).byteLength, copy.bodyUsed);
    try { req.clone(); } catch (error) { console.log('used', error instanceof TypeError); }
}
main();
