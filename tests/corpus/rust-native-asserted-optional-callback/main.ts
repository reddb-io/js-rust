// @rust-only
// @no-engine
type Context = { code: number }
type Ack = () => void
type RequiredHandler = (input: unknown, ctx: Context, ack: Ack) => Promise<void>
type OptionalHandler = (input: unknown, ctx: Context, ack?: Ack) => void | Promise<void>
type Handler = OptionalHandler | ((input: unknown, ctx: Context) => unknown)
type Row = { kind: string, handler: Handler }
type Definition = {routes: Row[]}
type EventBuilder = {handler(fn: RequiredHandler): void}
function create(definition: Definition) {
  const builder: EventBuilder = {
    handler(fn: RequiredHandler) {
      definition.routes.push({ kind: 'event', handler: fn as OptionalHandler })
    }
  }
  return builder
}
async function run() {
  const d:Definition = {routes:[]}
  const builder=create(d)
  const fn: RequiredHandler = async (_data, ctx, ack) => {
    console.log(ctx.code)
    ack()
  }
  builder.handler(fn)
  const { handler } = d.routes[0]
  console.log((handler as unknown) === (fn as unknown))
  await handler('value', { code: 7 }, () => console.log('called'))
}
void run()
