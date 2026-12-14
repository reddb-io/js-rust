// @rust-only
// @no-engine
import { statSync } from 'node:fs'
const stat = statSync('tsconfig.json')
console.log(stat.mtime.getTime() === Math.round(stat.mtimeMs))
console.log(stat.atime.getTime() === Math.round(stat.atimeMs))
console.log(statSync('tsconfig.json').mtime.toISOString() === new Date(Math.round(stat.mtimeMs)).toISOString())
