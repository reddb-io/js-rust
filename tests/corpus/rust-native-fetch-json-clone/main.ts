// @rust-only
// @no-engine
async function main() {
    const r = Response.json({ ok: true, id: 7 }, { status: 201 });
    const c = r.clone();
    console.log(r.status, c.status, r.headers.get('content-type'), r.bodyUsed);
    console.log(await r.text(), c.bodyUsed, await c.text());
    const input = new Request('https://example.test/', { method: 'post', body: '{"id":7}' });
    const data = await input.json() as { id: number };
    console.log(data.id, input.bodyUsed);
    try { await new Response('invalid').json(); } catch (error) { console.log(error instanceof SyntaxError); }
    const redirect = Response.redirect('https://example.test', 307);
    console.log(redirect.status, redirect.headers.get('location'), redirect.body === null);
}
main();
