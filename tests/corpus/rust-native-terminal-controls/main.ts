// @rust-only
// @no-engine
import { arch, platform } from 'node:os'
import { clearLine, clearScreenDown, cursorTo, moveCursor } from 'node:readline'
console.log(arch() === process.arch, platform() === process.platform)
console.log(cursorTo(process.stdout, 0), cursorTo(process.stdout, 4, 2))
console.log(moveCursor(process.stdout, 0, -1), moveCursor(process.stdout, 3, -4))
console.log(moveCursor(process.stdout, -1, 2), moveCursor(process.stdout, 0, 0))
console.log(clearLine(process.stdout, -1), clearLine(process.stdout, 0))
console.log(clearLine(process.stderr, 1), clearScreenDown(process.stderr))
