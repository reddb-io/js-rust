// @rust-only
// @no-engine
import os from 'node:os'
const first = process.cpuUsage()
const total = os.totalmem()
const free = os.freemem()
console.log(Number.isInteger(free), free >= 0 && free <= total)
const cpus = os.cpus()
let idle = 0
let work = 0
let valid = true
for (const cpu of cpus) {
  const times = cpu.times
  idle += times.idle
  work += times.user + times.nice + times.sys + times.irq
  if (typeof cpu.model !== 'string' || !Number.isFinite(cpu.speed)) valid = false
}
console.log(Array.isArray(cpus), valid, Number.isFinite(idle), Number.isFinite(work))
if (process.platform === 'win32' || process.platform === 'linux') {
  console.log(cpus.length > 0, idle + work > 0, free > 0)
}
const second = process.cpuUsage()
console.log(Number.isInteger(second.user), Number.isInteger(second.system))
console.log(second.user >= first.user, second.system >= first.system)
