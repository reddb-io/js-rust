// @rust-only
// @no-engine
let calls = 0
const response = {
  headers: {
    entries(): [string, string][] {
      calls++
      return [["X", "1"], ["X", "2"]]
    }
  }
}
console.log(JSON.stringify(Object.fromEntries(response.headers.entries())), calls)
