// Even an unrelated declaration-backed import creates a second view of
// the recursive policy graph. Both views must agree on mutable storage.
import { label } from './label.js'

interface Policy {
  id: string
  children?: Policy[]
}
interface Channel {
  name: string
  coLocatedPolicies?: readonly Policy[]
}

function createRegistrationService<C extends Channel>() {
  function registerChannel(table: Map<string, C>, channel: C): void {
    table.set(channel.name, channel)
  }
  function append(items: C[], channel: C): void {
    items.push(channel)
  }
  return { registerChannel, append }
}

function createServer(): void {
  const service = createRegistrationService()
  const table = new Map<string, Channel>()
  const items: Channel[] = []
  const channel: Channel = { name: label('news') }
  service.registerChannel(table, channel)
  service.append(items, channel)
  console.log(table.get('news') === channel, items[0] === channel)
}

createServer()
