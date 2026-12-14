// @rust-only
// @no-engine
type Context = { code: number }
type Handler = ((input: any, ctx: Context, next: () => string) => any)
  | ((input: any, ctx: Context) => any)

function adapt(handler: (value: any, ctx: any) => any): Handler {
  return handler
}
const fn = (s: any, ctx: any) => s + ctx.code
const adapted = adapt(fn)
console.log(adapted('task', {code: 42}, () => 'unused'))
console.log(adapted === fn)
