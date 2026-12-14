// @rust-only
// @no-engine
async function run() {
  const values = { 0: 257, 1: -1, length: 3 }
  const bytes = new Uint8Array(await Promise.resolve(values))
  console.log(bytes.length, bytes[0], bytes[1], bytes[2])
  try {
    const fail = new Uint8Array(await Promise.reject<ArrayBuffer>(new Error('stop')))
    console.log(fail.length)
  } catch (err) {
    console.log('rejected')
  }
}
run()
