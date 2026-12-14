// @rust-only
// @no-engine
interface Active {
  requests: { size: number }
  streams: { size: number }
}
interface Client {
  requests: { size: number }
  streams: { size: number }
  id: string
  pending: number
}
export function cancel(client: Active, send: (c: Active) => void) {
  client.requests.size -= 1
  send(client)
}
function handle(client: Client) {
  cancel(client, c => reply(c as Client))
  function reply(client: Client) {
    client.pending -= 1
    client.streams.size += 1
    console.log(client.id, client.pending, client.requests.size)
  }
}
const original: Client = {
  id: 'tcp',
  pending: 3,
  requests: { size: 1 },
  streams: { size: 1 }
}
handle(original)
console.log(original.pending, original.streams.size)
