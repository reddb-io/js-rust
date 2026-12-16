const {parse, format, resolve} = require("node:url");
for (const text of ["https://EXAMPLE.test:443/a/../b?x=1#part", "/hello?x=a+b", "https://example.test"]) {
    const parsed = parse(text);
    console.log(parsed.protocol, parsed.hostname, parsed.port, parsed.path, parsed.href, parsed.query);
}
console.log(format({protocol: 'https:', hostname: 'example.test', port: 444, pathname: '/a?b', search: 'q=1', hash: 'ok'}));
console.log(resolve('https://example.test/a/b', '../hello?q=1'));
