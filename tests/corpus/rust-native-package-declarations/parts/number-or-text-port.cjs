function listen(opts) { let port = 3000; if (opts.port) port = opts.port; return "p" + port + (port.length || ""); }
console.log(listen({}), listen({ port: 80 }), listen(JSON.parse('{"port":"99"}')));
