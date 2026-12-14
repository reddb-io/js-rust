// @rust-only
// @no-engine
import { createHash } from 'node:crypto'

console.log(createHash('sha256').update('abc').digest('base64url'))
console.log(createHash('sha1').update(Buffer.from('x')).digest('base64url'))
console.log(createHash('sha256').update('a').update('bc').digest('base64url'))
console.log(createHash('sha256').update('a').update(Buffer.from('bc')).digest('base64url'))
console.log(createHash('sha256').digest('base64url'))
console.log(createHash('sha256').update('abc').digest('base64'))
