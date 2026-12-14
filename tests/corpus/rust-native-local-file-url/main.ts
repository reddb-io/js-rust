// @rust-only
// @no-engine
import { pathToFileURL } from "node:url"

async function load(path: string) {
  try {
    const fileUrl = pathToFileURL(path).href
    const mod = await import(fileUrl)
    console.log(mod.default)
  } catch (error) {
    console.log((error as NodeJS.ErrnoException).code)
  }
}
async function main() {
  await load("js-rust-missing-file-109.mjs")
  if (process.argv[2]) await load(process.argv[2])
}
void main()
