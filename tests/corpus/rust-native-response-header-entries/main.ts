// @rust-only
// @no-engine
function values(response: Response) {
  return Object.fromEntries(response.headers.entries())
}
const response = new Response("OK", { headers: [["X-Z", "a"], ["X-Test", "x"], ["X-Test", "y"]] })
console.log(JSON.stringify(values(response)))
