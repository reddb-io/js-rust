function inner(id) { return async (p) => ({ id, p: p.x }); }
function outer() { let provider = async (p) => { provider = inner("i"); return provider(p); }; return (p) => provider(p).catch(async (e) => { throw e; }); }
outer()({ x: 1 }).then((v) => console.log(JSON.stringify(v)), (e) => console.log("ERR", e.message));
