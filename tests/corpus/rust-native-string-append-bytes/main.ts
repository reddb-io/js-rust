// @rust-only
// @no-engine
let text = ''
function append(chunk: string | Buffer) {
  text += chunk
}
append('início:')
append(Buffer.from('ação'))
append(Buffer.from([0x21]))
console.log(text)

let joined = 'bytes='
joined += new Uint8Array([3, 7])
console.log(joined)

class Log {
  data = ''
  write(chunk: string | Buffer) {
    this.data += chunk
  }
}
const log = new Log()
log.write('buf=')
log.write(Buffer.from('olá'))
console.log(log.data)
