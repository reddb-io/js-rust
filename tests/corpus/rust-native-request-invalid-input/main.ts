// @rust-only
// @no-engine
for (const url of ['/api', 'http://a:b@example.test/']) {
    try { new Request(url); } catch (error) { console.log('url', error instanceof TypeError); }
}
for (const method of ['GET', 'head', 'bad name', 'trace', 'CONNECT', 'TRACK']) {
    try { new Request('https://example.test/', { method, body: 'body' }); }
    catch (error) { console.log(method, error instanceof TypeError); }
}
function local() {
    class Request {
        constructor(publicValue: string) { this.url = publicValue; }
        url: string;
    }
    console.log(new Request('/local').url);
}
local();
