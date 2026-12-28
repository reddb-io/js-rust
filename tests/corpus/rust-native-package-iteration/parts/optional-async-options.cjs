function wrap(p) { const f = async (q) => { const g = (name) => p.config?.[name] ?? q?.[name]; const x = p.logins ? await resolve(p.logins) : void 0; return [x, g("region")]; }; return f; }
async function resolve(l) { return Object.keys(l).join(); }
wrap({ logins: { a: 1 }, config: { region: "r" } })({}).then((v) => console.log(v[0], v[1]));
