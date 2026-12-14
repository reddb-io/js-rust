// @rust-only
// @no-engine
type Primitive = string | boolean | number | null
type Value = Primitive | Value[] | { [key: string]: Value }
interface Base {
  command: string[]
  options: Record<string, Primitive | Primitive[]>
  rest: string[]
}
type Parsed = Base & Record<string, Record<string, Value> | Base[keyof Base]>
type Context = { result: Parsed }
function run(args: string[]) {
  const ctx: Context = {
    result: {
      command: ['echo'], options: {}, rest: args, data: {}, headers: {}
    } as Parsed
  }
  console.log(ctx.result.command[0], Object.keys(ctx.result.data).length, Object.keys(ctx.result.headers).length)
}
run([])
