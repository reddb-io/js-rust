// @rust-only
// @no-engine
async function run() {
  const req = new Request("http://example.test/home", { headers: { "X-Key": "value" } })
  const res = await Promise.resolve(new Response(null, { headers: req.headers }))
  const saved = Object.fromEntries(res.headers.entries())
  res.headers.set('x-key', 'update')
  console.log(JSON.stringify(saved), JSON.stringify(Object.fromEntries(res.headers.entries())))
}
run()
