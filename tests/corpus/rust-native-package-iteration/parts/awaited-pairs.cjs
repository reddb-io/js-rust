function resolve(logins) { return Promise.all(Object.keys(logins).reduce((arr, name) => { arr.push([name, logins[name]]); return arr; }, [])).then((pairs) => pairs.reduce((out, [k, v]) => { out[k] = v; return out; }, {})); }
resolve({ a: "x" }).then((o) => console.log(JSON.stringify(o)));
