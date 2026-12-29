var __name = (target, value) => Object.defineProperty(target, "name", { value, configurable: true });
function inner({ client, id }) { return async (props) => ({ id, client: client.name, p: props.x }); }
function outer({ pool, cache = { getItem: async (k) => null, setItem: async () => {} }, client }) {
  const key = "k" + pool;
  let provider = __name(async (props) => {
    const _client = client ?? { name: "c", async send() { return { IdentityId: "id" }; } };
    let identityId = key && await cache.getItem(key);
    if (!identityId) { const { IdentityId = fail() } = await _client.send({}); identityId = IdentityId; if (key) { Promise.resolve(cache.setItem(key, identityId)).catch(() => {}); } }
    provider = inner({ client: _client, id: identityId });
    return provider(props);
  }, "provider");
  return (props) => provider(props).catch(async (err) => { throw err; });
}
function fail() { throw new Error("no id"); }
outer({ pool: "p" })({ x: 1 }).then((v) => console.log(JSON.stringify(v)), (e) => console.log("ERR", e));
