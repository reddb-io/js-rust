// @rust-only
// @no-engine
import { statSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
const filename = fileURLToPath(import.meta.url)
const stat = statSync(filename)
console.log(stat.mtime.getTime() === Math.round(stat.mtimeMs))
console.log(stat.atime.getTime() === Math.round(stat.atimeMs))
console.log(statSync(filename).mtime.toISOString() === new Date(Math.round(stat.mtimeMs)).toISOString())
