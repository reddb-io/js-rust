// @rust-only
// @no-engine
export {}
type Job = { kind: 'copy', path: string } | { kind: 'done', count: number }
function makeWorker() {
  let last = ''
  async function execute(job: Job, log: (msg: string) => void) {
    last = job.kind === 'copy' ? job.path : String(job.count)
    log(last)
  }
  function result() { return last }
  return { execute, result }
}
function start() {
  const worker = makeWorker()
  async function run(job: Job) {
    await worker.execute(job, (msg) => console.log('ran', msg))
    console.log(worker.result())
  }
  return run
}
async function main() {
  const run = start()
  await run({ kind: 'copy', path: 'ok' })
  await run({ kind: 'done', count: 3 })
}
main()
