// @rust-only
// @no-engine
function show(params: URLSearchParams) {
  for (const [key, value] of params.entries()) {
    console.log(key, value)
  }
  console.log(JSON.stringify(Object.fromEntries(params.entries())))
}
show(new URLSearchParams('a=1&b=2&a=3&encoded=hello+world'))
