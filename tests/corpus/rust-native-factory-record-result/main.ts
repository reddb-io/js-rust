// @rust-only
// @no-engine
type Mode = { kind: 'local', path: string } | { kind: 'remote', port: number }
interface Plan { mode: Mode, next: () => number }
function makeBuilder(mode: Mode) {
  let count = 0
  const plan: Plan = { mode, next: () => ++count }
  function build(): Plan { return plan }
  return { build }
}
function makeExecutor() {
  function execute(plan: Plan) { console.log(plan.mode.kind, plan.next()) }
  return { execute }
}
function start(mode: Mode) {
  const builder = makeBuilder(mode)
  const getPlan = builder.build
  const first = getPlan()
  const other = getPlan()
  console.log(first === other, first.next(), other.next(), other.mode.kind)
  const executor = makeExecutor()
  executor.execute(other)
  const captured = makeBuilder(mode)
  return () => captured.build().next()
}
const next = start({ kind: 'local', path: 'here' })
console.log(next(), next())
