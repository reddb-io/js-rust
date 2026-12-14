// @rust-only
// @no-engine
function invoke(callback: (...args: any[]) => void, original: string[]) {
  callback(original, {verbose: true})
}

function parseArgs(values: string[]): string {
  values[0] = 'first'
  values.push('tail')
  return values.join(':')
}

const args = ['head', 'second']
invoke((values: string[], opts: any) => {
  console.log(values === args, opts.verbose, parseArgs(values))
  console.log(values.length, args.length, args[0])
}, args)
console.log(args.join(','))

function invokeMore(callback: (...args: any[]) => void, nums: number[], flags: boolean[]) {
  callback(nums, flags)
}

function update(nums: number[], flags: boolean[]) {
  nums.push(7)
  flags[0] = true
}

const numbers = [0]
const flags = [false]
invokeMore((ns: number[], fs: boolean[]) => update(ns, fs), numbers, flags)
console.log(numbers.join(','), flags[0])
