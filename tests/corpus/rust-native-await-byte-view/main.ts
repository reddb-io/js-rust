// @rust-only
// @no-engine
async function run() {
  const data = new ArrayBuffer(3)
  const owner = new Uint8Array(data)
  owner[0] = 12
  const view = new Uint8Array(await Promise.resolve(data))
  view[1] = 44
  console.log(view.length, view[0], owner[1])
  const copy = new Uint8Array(await Promise.resolve(owner))
  copy[1] = 88
  console.log(copy[1], owner[1])
}
run()
