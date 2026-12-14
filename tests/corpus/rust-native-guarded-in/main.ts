// @rust-only
// @no-engine
type Item = { handler: (id: string) => string, input?: string }
type Action = Item | ((id: string) => string)
function run(actions: Record<string, Action>) {
  for (const [name, action] of Object.entries(actions)) {
    const isObj = typeof action === 'object' && 'handler' in action
    const value = isObj ? action.handler(name) : action(name)
    console.log(value, isObj ? action.input : undefined)
  }
}
run({ one: { handler: name => name + '!', input: 'present' }, two: name => name + '?' })
