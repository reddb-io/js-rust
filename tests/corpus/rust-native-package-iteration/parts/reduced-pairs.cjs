function resolve(logins) { return Object.keys(logins).reduce((arr, name) => { const t = logins[name]; if (typeof t === "string") { arr.push([name, t]); } else { arr.push(t().then((v) => [name, v])); } return arr; }, []); }
const list = resolve({ a: "x", b: async () => "y" });
console.log(list.length);
Promise.all(list).then((pairs) => { console.log(pairs.length, pairs[1][1]); return pairs.reduce((out, [k, v]) => { out[k] = v; return out; }, {}); }).then((o) => console.log(JSON.stringify(o)));
