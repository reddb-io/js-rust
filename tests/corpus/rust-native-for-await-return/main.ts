// @rust-only
// @no-engine
async function* values(mode: string) {
  try {
    yield 1
    yield 2
  } finally {
    console.log('closed')
    if (mode === 'throw' || mode === 'fail') throw new Error('close')
  }
}
function select(n: number) {
  console.log('selected', n)
  return n + 10
}
async function read(mode: string): Promise<number> {
  for await (const n of values(mode)) {
    if (n === 1) continue
    if (mode === 'break') break
    if (mode === 'return' || mode === 'fail') return select(n)
    if (mode === 'throw') throw new Error('body')
  }
  return 0
}
async function main() {
  console.log('returned', await read('return'))
  console.log('break', await read('break'))
  console.log('done', await read('done'))
  try {
    await read('fail')
  } catch (e) {
    console.log('failure', (e as Error).message)
  }
  try {
    await read('throw')
  } catch (e) {
    console.log('caught', (e as Error).message)
  }
}
main()
