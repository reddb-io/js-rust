// @rust-only
// @no-engine
async function useBuffer() {
  const { Buffer } = await import('node:buffer')
  const { Buffer: Bytes } = await import('buffer')
  const bytes = Buffer.from('olá')
  console.log(typeof Buffer, Bytes === Buffer, bytes.length, bytes.toString())
  console.log(Bytes.isBuffer(bytes), Bytes.from('js').toString('hex'))
}
const pending = useBuffer()
console.log('before')
pending.then(() => console.log('done'))
