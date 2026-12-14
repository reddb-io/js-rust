// @rust-only
// @no-engine
function invoke(fn: (...args: any[]) => void) {
  fn('file', 3, false, ['a', 'b'])
}
invoke((url: string, retries: number, quiet: boolean, args: string[]) => {
  const options = { url, retries, quiet, args }
  console.log(options.url, options.retries, options.quiet, options.args.join('/'))
})
